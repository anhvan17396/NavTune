use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::audio::processor::AudioProcessor;
use crate::audio::resampler::Resampler;
use crate::audio::yamnet::{YamNet, CLASS_COUNT, PATCH_SAMPLES, SAMPLE_RATE};
use crate::model::l10n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentKind {
    Speech,
    Rap,
    Rock,
    Electronic,
    Classical,
    Jazz,
    Piano,
    Acoustic,
    Pop,
}

impl ContentKind {
    pub const ALL: [ContentKind; 9] = [
        ContentKind::Speech,
        ContentKind::Rap,
        ContentKind::Rock,
        ContentKind::Electronic,
        ContentKind::Classical,
        ContentKind::Jazz,
        ContentKind::Piano,
        ContentKind::Acoustic,
        ContentKind::Pop,
    ];

    pub fn preset_id(self) -> &'static str {
        match self {
            ContentKind::Speech => "podcast",
            ContentKind::Rap => "rap",
            ContentKind::Rock => "rock",
            ContentKind::Electronic => "edm",
            ContentKind::Classical => "classical",
            ContentKind::Jazz => "jazz",
            ContentKind::Piano => "piano",
            ContentKind::Acoustic => "acoustic",
            ContentKind::Pop => "pop",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            ContentKind::Speech => tr("Lời nói / Podcast", "Speech / Podcast"),
            ContentKind::Rap => tr("Rap", "Rap"),
            ContentKind::Rock => tr("Guitar điện / Rock", "Electric guitar / Rock"),
            ContentKind::Electronic => tr("Nhạc điện tử", "Electronic"),
            ContentKind::Classical => tr("Dàn nhạc / Cổ điển", "Orchestral / Classical"),
            ContentKind::Jazz => tr("Kèn / Jazz", "Horns / Jazz"),
            ContentKind::Piano => tr("Piano", "Piano"),
            ContentKind::Acoustic => tr("Guitar mộc / Acoustic", "Acoustic guitar"),
            ContentKind::Pop => tr("Nhạc có lời / Pop", "Vocal music / Pop"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContentResult {
    pub kind: Option<ContentKind>,
    pub summary: String,
    pub is_pause: bool,
    pub hint: Option<ContentKind>,
}

impl ContentResult {
    pub fn new(kind: Option<ContentKind>, summary: impl Into<String>) -> Self {
        Self {
            kind,
            summary: summary.into(),
            is_pause: false,
            hint: None,
        }
    }
}

#[derive(Default)]
pub struct AutoPresetPolicy {
    pending: Option<ContentKind>,
    held: Option<ContentKind>,
    count: usize,
    pop_run: usize,
    quiet_run: usize,
}

impl AutoPresetPolicy {
    pub const CONFIRMATIONS: usize = 3;
    pub const POP_CONFIRMATIONS: usize = 6;
    pub const POP_TO_RELEASE: usize = 20;
    pub const SPEECH_TO_RELEASE: usize = 8;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.pending = None;
        self.held = None;
        self.count = 0;
        self.pop_run = 0;
        self.quiet_run = 0;
    }

    pub fn next(&mut self, result: &ContentResult) -> Option<ContentKind> {
        if result.is_pause {
            self.held = None;
            return None;
        }
        let Some(kind) = result.kind else {
            self.quiet_run += 1;
            if self.quiet_run >= 2 {
                self.held = None;
            }
            return None;
        };
        self.quiet_run = 0;

        if kind == ContentKind::Pop {
            if let Some(style) = self.held {
                self.pop_run = if result.hint == Some(style) { 0 } else { self.pop_run + 1 };
                let limit = if style == ContentKind::Speech {
                    Self::SPEECH_TO_RELEASE
                } else {
                    Self::POP_TO_RELEASE
                };
                if self.pop_run < limit {
                    return None;
                }
            }
        } else {
            self.pop_run = 0;
        }

        if Some(kind) == self.pending {
            self.count += 1;
        } else {
            self.pending = Some(kind);
            self.count = 1;
        }

        let needed = if kind == ContentKind::Pop {
            Self::POP_CONFIRMATIONS
        } else {
            Self::CONFIRMATIONS
        };
        if self.count < needed {
            return None;
        }
        self.held = if kind == ContentKind::Pop { None } else { Some(kind) };
        Some(kind)
    }
}

pub const PATCH_HOP: usize = SAMPLE_RATE * 3 / 4;
const PATCHES_PER_RESULT: usize = 2;
pub const MIN_EVIDENCE: f64 = 0.15;
pub const HINT_EVIDENCE: f64 = MIN_EVIDENCE / 3.0;
pub const TALK_OVER_MUSIC: f64 = 0.67;

pub const MUSIC_LABELS: &[&str] = &["Music"];
pub const SPEECH_LABELS: &[&str] = &["Speech"];
pub const VOICE_LABELS: &[&str] = &["Singing", "Rapping"];
pub const CANDIDATES: &[(ContentKind, &[&str])] = &[
    (ContentKind::Rap, &["Rapping", "Hip hop music"]),
    (
        ContentKind::Rock,
        &[
            "Electric guitar",
            "Rock music",
            "Heavy metal",
            "Punk rock",
            "Grunge",
            "Progressive rock",
            "Rock and roll",
            "Psychedelic rock",
        ],
    ),
    (
        ContentKind::Electronic,
        &[
            "Synthesizer",
            "Scratching (performance technique)",
            "Electronic music",
            "House music",
            "Techno",
            "Dubstep",
            "Drum and bass",
            "Electronica",
            "Electronic dance music",
            "Trance music",
        ],
    ),
    (
        ContentKind::Classical,
        &[
            "Orchestra",
            "Violin, fiddle",
            "Cello",
            "Bowed string instrument",
            "String section",
            "Harp",
            "Classical music",
            "Opera",
        ],
    ),
    (
        ContentKind::Jazz,
        &[
            "Saxophone",
            "Trumpet",
            "Brass instrument",
            "Double bass",
            "Vibraphone",
            "Jazz",
            "Swing music",
        ],
    ),
    (ContentKind::Piano, &["Piano", "Electric piano"]),
    (
        ContentKind::Acoustic,
        &["Acoustic guitar", "Ukulele", "Strum", "Folk music", "Bluegrass"],
    ),
];

pub fn all_labels() -> Vec<&'static str> {
    let mut out = Vec::new();
    for &l in MUSIC_LABELS.iter().chain(SPEECH_LABELS).chain(VOICE_LABELS) {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    for &(_, list) in CANDIDATES {
        for &l in list {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

pub fn classify_scores<F: Fn(&str) -> f64>(score: F) -> (Option<ContentKind>, Option<ContentKind>) {
    let max_of = |labels: &[&str]| -> f64 {
        labels
            .iter()
            .map(|&l| score(l))
            .fold(f64::NEG_INFINITY, f64::max)
    };

    let music = max_of(MUSIC_LABELS);
    let speech = max_of(SPEECH_LABELS);
    if music.max(speech) <= 0.2 {
        return (None, None);
    }
    let sung = max_of(VOICE_LABELS) >= 0.3;
    if speech > music * 1.5 && !sung {
        return (Some(ContentKind::Speech), None);
    }

    let mut best_kind = CANDIDATES[0].0;
    let mut best_ev = -1.0f64;
    for &(kind, labels) in CANDIDATES {
        let prod = labels
            .iter()
            .fold(1.0, |p, &l| p * (1.0 - score(l).clamp(0.0, 1.0)));
        let ev = 1.0 - prod;
        if ev > best_ev {
            best_ev = ev;
            best_kind = kind;
        }
    }

    let hint = if speech >= music * TALK_OVER_MUSIC && !sung {
        Some(ContentKind::Speech)
    } else if best_ev >= HINT_EVIDENCE {
        Some(best_kind)
    } else {
        None
    };

    let verdict = if best_ev > MIN_EVIDENCE {
        Some(best_kind)
    } else {
        Some(ContentKind::Pop)
    };
    (verdict, hint)
}

pub struct ContentAnalyzer {
    resampler: Resampler,
    labels: HashMap<&'static str, usize>,
    window: Vec<f32>,
    ordered: Vec<f32>,
    patch_sum: [f32; CLASS_COUNT],
    smoothed: [f32; CLASS_COUNT],
    converted: Vec<f32>,
    write: usize,
    filled: usize,
    since_patch: usize,
    patches: usize,
    pub model_time: Duration,
    pub analyses: usize,
}

impl ContentAnalyzer {
    pub fn new(model: &YamNet, sample_rate: usize) -> Self {
        let mut labels = HashMap::new();
        for l in all_labels() {
            let idx = model
                .index_of(l)
                .unwrap_or_else(|| panic!("YAMNet has no class named {l}"));
            labels.insert(l, idx);
        }
        Self {
            resampler: Resampler::new(sample_rate, SAMPLE_RATE),
            labels,
            window: vec![0.0; PATCH_SAMPLES],
            ordered: vec![0.0; PATCH_SAMPLES],
            patch_sum: [0.0; CLASS_COUNT],
            smoothed: [0.0; CLASS_COUNT],
            converted: vec![0.0; 4096],
            write: 0,
            filled: 0,
            since_patch: 0,
            patches: 0,
            model_time: Duration::ZERO,
            analyses: 0,
        }
    }

    pub fn sample_rate(&self) -> usize {
        self.resampler.input_rate()
    }

    pub fn clear_window(&mut self) {
        self.resampler.reset();
        self.filled = 0;
        self.since_patch = 0;
    }

    pub fn feed(&mut self, model: &mut YamNet, samples: &[f32]) -> Vec<ContentResult> {
        let mut results = Vec::new();
        let needed = self.resampler.max_output(samples.len());
        if self.converted.len() < needed {
            self.converted.resize(needed, 0.0);
        }
        let count = self.resampler.process(samples, &mut self.converted);
        for i in 0..count {
            self.window[self.write] = self.converted[i];
            self.write = (self.write + 1) % self.window.len();
            if self.filled < self.window.len() {
                self.filled += 1;
            }
            self.since_patch += 1;
            if self.filled == self.window.len() && self.since_patch >= PATCH_HOP {
                self.since_patch = 0;
                if let Some(res) = self.analyze(model) {
                    results.push(res);
                }
            }
        }
        results
    }

    fn analyze(&mut self, model: &mut YamNet) -> Option<ContentResult> {
        let tail = self.window.len() - self.write;
        self.ordered[..tail].copy_from_slice(&self.window[self.write..]);
        self.ordered[tail..].copy_from_slice(&self.window[..self.write]);

        let start = Instant::now();
        let scores = model.classify(&self.ordered);
        self.model_time += start.elapsed();
        self.analyses += 1;

        for k in 0..CLASS_COUNT {
            self.patch_sum[k] += scores[k];
        }
        self.patches += 1;
        if self.patches < PATCHES_PER_RESULT {
            return None;
        }
        for k in 0..CLASS_COUNT {
            self.smoothed[k] = self.smoothed[k] * 0.6 + (self.patch_sum[k] / self.patches as f32) * 0.4;
            self.patch_sum[k] = 0.0;
        }
        self.patches = 0;

        let (kind, hint) = classify_scores(|label| self.smoothed[self.labels[label]] as f64);
        let mut idxs: Vec<usize> = (0..CLASS_COUNT).collect();
        idxs.sort_by(|&a, &b| self.smoothed[b].total_cmp(&self.smoothed[a]));
        let summary = idxs
            .into_iter()
            .take(5)
            .map(|k| format!("{} {:.2}", model.class_names()[k], self.smoothed[k]))
            .collect::<Vec<_>>()
            .join(", ");

        Some(ContentResult {
            kind,
            summary,
            is_pause: false,
            hint,
        })
    }
}

pub type DetectedCallback = Arc<dyn Fn(u64, ContentResult) + Send + Sync>;
pub type MessageCallback = Arc<dyn Fn(String) + Send + Sync>;

struct DetectorState {
    source: Option<Arc<AudioProcessor>>,
    running: bool,
    unload: bool,
    disposed: bool,
    generation: u64,
    on_detected: Option<DetectedCallback>,
    on_message: Option<MessageCallback>,
}

/// Background thread listening to unprocessed audio input and reporting genre/speech.
/// Loads YAMNet lazily on first `start`, and immediately drops it (freeing ~15 MB) on `stop(true)`.
pub struct ContentDetector {
    shared: Arc<(Mutex<DetectorState>, Condvar)>,
    paused: Arc<AtomicBool>,
    live_generation: Arc<AtomicU64>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Default for ContentDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentDetector {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(DetectorState {
                    source: None,
                    running: false,
                    unload: false,
                    disposed: false,
                    generation: 0,
                    on_detected: None,
                    on_message: None,
                }),
                Condvar::new(),
            )),
            paused: Arc::new(AtomicBool::new(false)),
            live_generation: Arc::new(AtomicU64::new(0)),
            thread: Mutex::new(None),
        }
    }

    pub fn set_callbacks(&self, on_detected: DetectedCallback, on_message: MessageCallback) {
        let mut st = self.shared.0.lock().unwrap();
        st.on_detected = Some(on_detected);
        st.on_message = Some(on_message);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn start(&self, processor: Arc<AudioProcessor>) -> u64 {
        let generation = {
            let mut st = self.shared.0.lock().unwrap();
            if st.disposed {
                return st.generation;
            }
            st.source = Some(processor);
            st.running = true;
            st.generation += 1;
            self.live_generation.store(st.generation, Ordering::Release);
            st.generation
        };
        {
            let mut th = self.thread.lock().unwrap();
            if th.is_none() {
                let shared = self.shared.clone();
                let paused = self.paused.clone();
                let live_gen = self.live_generation.clone();
                *th = Some(
                    thread::Builder::new()
                        .name("NavTune content detector".into())
                        .spawn(move || run_loop(shared, paused, live_gen))
                        .expect("spawn content detector"),
                );
            }
        }
        self.shared.1.notify_all();
        generation
    }

    pub fn stop(&self, release_model: bool) {
        let mut st = self.shared.0.lock().unwrap();
        if st.disposed {
            return;
        }
        st.running = false;
        st.unload |= release_model;
        st.generation += 1;
        self.live_generation.store(st.generation, Ordering::Release);
        self.shared.1.notify_all();
    }

    pub fn dispose(&self) {
        {
            let mut st = self.shared.0.lock().unwrap();
            if st.disposed {
                return;
            }
            st.disposed = true;
            st.running = false;
            st.unload = true;
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ContentDetector {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn run_loop(
    shared: Arc<(Mutex<DetectorState>, Condvar)>,
    paused: Arc<AtomicBool>,
    live_gen: Arc<AtomicU64>,
) {
    let mut model: Option<YamNet> = None;
    let mut analyzer: Option<ContentAnalyzer> = None;
    let mut failed = false;
    let mut gap = false;
    let mut was_paused = false;
    let mut seen = 0u64;
    let mut position = 0i64;
    let mut last_audio = Instant::now();
    let mut chunk = vec![0.0f32; 8192];
    let mut reported = Duration::ZERO;

    loop {
        let (processor, current, on_detected, on_message) = {
            let mut st = shared.0.lock().unwrap();
            if st.disposed {
                return;
            }
            if !st.running && st.unload {
                model = None;
                analyzer = None;
                st.unload = false;
            }
            if !st.running || failed {
                let _guard = shared.1.wait(st).unwrap();
                continue;
            }
            (
                st.source.clone(),
                st.generation,
                st.on_detected.clone(),
                st.on_message.clone(),
            )
        };

        let Some(processor) = processor else {
            let st = shared.0.lock().unwrap();
            let _ = shared.1.wait_timeout(st, Duration::from_millis(200));
            continue;
        };

        let rate = processor.sample_rate().round() as usize;
        if rate == 0 {
            let st = shared.0.lock().unwrap();
            let _ = shared.1.wait_timeout(st, Duration::from_millis(200));
            continue;
        }

        if current != seen || analyzer.as_ref().map(|a| a.sample_rate()) != Some(rate) {
            if model.is_none() {
                let t0 = Instant::now();
                match YamNet::load() {
                    Ok(m) => {
                        if let Some(ref msg) = on_message {
                            msg(format!(
                                "Content detection: YAMNet loaded in {:.0} ms",
                                t0.elapsed().as_secs_f64() * 1000.0
                            ));
                        }
                        model = Some(m);
                    }
                    Err(e) => {
                        failed = true;
                        if let Some(ref msg) = on_message {
                            msg(format!("Content detection stopped: {e}"));
                        }
                        continue;
                    }
                }
            }
            analyzer = Some(ContentAnalyzer::new(model.as_ref().unwrap(), rate));
            position = processor.input_write_position();
            last_audio = Instant::now();
            seen = current;
            gap = false;
        }

        let m = model.as_mut().unwrap();
        let a = analyzer.as_mut().unwrap();

        if paused.load(Ordering::Relaxed) {
            position = processor.input_write_position();
            was_paused = true;
        } else {
            if was_paused {
                a.clear_window();
                was_paused = false;
            }
            let mut heard = false;
            loop {
                let count = processor.read_input(&mut position, &mut chunk);
                if count == 0 {
                    break;
                }
                heard = true;
                for result in a.feed(m, &chunk[..count]) {
                    if live_gen.load(Ordering::Acquire) == current {
                        if let Some(ref cb) = on_detected {
                            cb(current, result);
                        }
                    }
                }
            }
            if heard {
                last_audio = Instant::now();
                gap = false;
            } else if !gap && last_audio.elapsed() > Duration::from_secs(1) {
                a.clear_window();
                gap = true;
                if live_gen.load(Ordering::Acquire) == current {
                    if let Some(ref cb) = on_detected {
                        cb(
                            current,
                            ContentResult {
                                kind: None,
                                summary: "pause".to_string(),
                                is_pause: true,
                                hint: None,
                            },
                        );
                    }
                }
            }
            if a.analyses > 0
                && (a.model_time.saturating_sub(reported) >= Duration::from_secs(60)
                    || (reported.is_zero() && a.analyses == 4))
            {
                reported = a.model_time;
                if let Some(ref msg) = on_message {
                    msg(format!(
                        "Content detection: {:.1} ms per analysis",
                        a.model_time.as_secs_f64() * 1000.0 / a.analyses as f64
                    ));
                }
            }
        }

        let st = shared.0.lock().unwrap();
        if !st.disposed && st.running && st.generation == current {
            let _ = shared.1.wait_timeout(st, Duration::from_millis(200));
        }
    }
}
