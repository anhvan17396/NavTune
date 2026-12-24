//! The running engine: which processes exist and play, the chains that shape them, standby and recovery.
//! Lives on the main thread; only the chains' IO runs elsewhere.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::audio::activity::ActivityMonitor;
use crate::audio::devices::{AudioDevice, nominal_sample_rate};
use crate::audio::hal::{AudioError, ObjectId};
use crate::audio::processes::{AudioProcess, ProcessTable};
use crate::audio::processor::AudioProcessor;
use crate::audio::router::{AudioRouter, ChainSound, RouteProblem};
use crate::model::app_rule::{AppRoute, AppRule};

/// How long nothing must play before the engine goes to standby.
const IDLE_DELAY: Duration = Duration::from_secs(10);
const HEALTH_INTERVAL: Duration = Duration::from_secs(2);
/// Apps say they play, yet nothing but silence has arrived for this long: most likely the permission is missing.
const SILENCE_LIMIT: Duration = Duration::from_secs(20);
/// Input quieter than this is silence.
const SILENCE_LEVEL: f32 = 1e-4;

/// Size of the audio blocks: smaller means less delay, larger survives a busier CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LatencyMode {
    Low,
    #[default]
    Balanced,
    Safe,
}

impl LatencyMode {
    /// Frames per block; `None` keeps the size macOS picks for the device.
    fn buffer_frames(self) -> Option<u32> {
        match self {
            Self::Low => Some(256),
            Self::Balanced => None,
            Self::Safe => Some(1024),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    Off,
    /// Processing audio.
    Running,
    /// Set up but paused because nothing is playing: no CPU use, and the Mac and headphones can sleep.
    Standby,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// Went to standby or came back from it.
    StateChanged,
    /// Audio stopped flowing or the device changed its sample rate; the engine should be started again.
    NeedsRestart(String),
    /// `has_no_signal` changed.
    SignalChanged,
}

/// An app that uses audio, one entry however many processes it plays through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioApp {
    pub app_id: String,
    pub name: String,
    pub path: Option<String>,
    pub is_playing: bool,
}

/// Notices that apps play but NavTune hears nothing.
#[derive(Default)]
struct SignalWatch {
    /// Sound has arrived since the engine started, so the permission is there and later silence is just a quiet video.
    heard: bool,
    silent_since: Option<Instant>,
    is_missing: bool,
}

impl SignalWatch {
    /// Returns true if `is_missing` changed.
    fn update(&mut self, now: Instant, is_playing: bool, level: f32) -> bool {
        self.heard |= level >= SILENCE_LEVEL;
        if is_playing && !self.heard {
            self.silent_since.get_or_insert(now);
        } else {
            self.silent_since = None;
        }
        let missing = self.silent_since.is_some_and(|since| now.duration_since(since) >= SILENCE_LIMIT);
        std::mem::replace(&mut self.is_missing, missing) != missing
    }

    /// Starts counting again, for instance after standby.
    fn restart(&mut self) {
        *self = Self { heard: self.heard, ..Self::default() };
    }
}

pub struct AudioEngine {
    router: AudioRouter,
    activity: ActivityMonitor,
    table: ProcessTable,
    processes: Vec<AudioProcess>,
    /// Processes the engine doesn't process: apps left untouched or muted. They don't keep it awake.
    ignored: HashSet<ObjectId>,
    state: EngineState,
    device: Option<AudioDevice>,
    sample_rate: f64,
    idle_since: Option<Instant>,
    signal: SignalWatch,
    last_health: Instant,
    last_callbacks: i64,
}

impl AudioEngine {
    /// `on_activity` runs on the main thread when a process starts or stops playing; call `activity_changed` then.
    pub fn new(on_activity: impl Fn() + 'static) -> Self {
        Self {
            router: AudioRouter::default(),
            activity: ActivityMonitor::new(on_activity),
            table: ProcessTable::default(),
            processes: Vec::new(),
            ignored: HashSet::new(),
            state: EngineState::Off,
            device: None,
            sample_rate: 48000.0,
            idle_since: None,
            signal: SignalWatch::default(),
            last_health: Instant::now(),
            last_callbacks: 0,
        }
    }

    pub fn state(&self) -> EngineState {
        self.state
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    pub fn latency_ms(&self) -> Option<f64> {
        (self.state == EngineState::Running).then(|| self.router.main().latency_ms()).flatten()
    }

    /// Apps play but only silence arrives.
    pub fn has_no_signal(&self) -> bool {
        self.signal.is_missing
    }

    /// The chain most apps go through.
    pub fn processor(&self) -> &Arc<AudioProcessor> {
        self.router.main().processor()
    }

    /// The chain that is loudest right now, for meters and graphs.
    pub fn loudest(&self) -> &Arc<AudioProcessor> {
        self.router
            .processors()
            .max_by(|a, b| a.current_output_level().total_cmp(&b.current_output_level()))
            .unwrap_or_else(|| self.processor())
    }

    pub fn muted_count(&self) -> usize {
        self.router.muted_count()
    }

    // MARK: - Processes

    /// Re-reads the process list. Returns true if it changed; call `route` then.
    pub fn refresh_processes(&mut self) -> bool {
        let current = self.table.refresh();
        if current == self.processes {
            return false;
        }
        self.activity.track(current.iter().map(|p| p.id));
        self.processes = current;
        true
    }

    /// Apps that use audio, playing ones first, then by name.
    pub fn apps(&self) -> Vec<AudioApp> {
        let mut apps: BTreeMap<&str, AudioApp> = BTreeMap::new();
        for process in &self.processes {
            let Some(owner) = &process.owner else { continue };
            let is_playing = self.activity.playing().contains(&process.id);
            apps.entry(&owner.bundle_id).and_modify(|app| app.is_playing |= is_playing).or_insert_with(|| AudioApp {
                app_id: owner.bundle_id.clone(),
                name: owner.name.clone(),
                path: owner.path.clone(),
                is_playing,
            });
        }
        let mut apps: Vec<AudioApp> = apps.into_values().collect();
        apps.sort_by_cached_key(|app| (!app.is_playing, app.name.to_lowercase()));
        apps
    }

    /// Something is playing that isn't silenced, whether or not NavTune processes it.
    pub fn is_anything_playing(&self) -> bool {
        !self.activity.playing().is_empty()
    }

    /// Audio the engine would process is playing.
    fn has_work(&self) -> bool {
        self.activity.playing().iter().any(|id| !self.ignored.contains(id))
    }

    // MARK: - Lifecycle

    pub fn start(&mut self, device: &AudioDevice, latency: LatencyMode, rules: &[AppRule]) -> Result<(), AudioError> {
        self.stop();
        self.router.start(device, latency.buffer_frames(), rules, &self.processes)?;
        self.sample_rate = self.processor().sample_rate();
        self.device = Some(device.clone());
        self.state = EngineState::Running;
        self.watch_from(Instant::now());
        Ok(())
    }

    /// Stops processing. Muted apps stay muted until `unmute_all`.
    pub fn stop(&mut self) {
        self.router.stop();
        self.device = None;
        self.state = EngineState::Off;
        self.idle_since = None;
        self.signal = SignalWatch::default();
    }

    pub fn unmute_all(&mut self) {
        self.router.unmute_all();
    }

    fn watch_from(&mut self, now: Instant) {
        self.last_health = now;
        self.last_callbacks = self.processor().callback_count();
        self.idle_since = None;
        self.signal.restart();
    }

    // MARK: - Routing

    /// Sends each app where its rule says. Pass no rules to undo them all.
    pub fn route(&mut self, rules: &[AppRule], sound: impl Fn(&AppRule) -> ChainSound) -> Vec<RouteProblem> {
        self.ignored = self
            .processes
            .iter()
            .filter(|p| {
                p.owner.as_ref().is_some_and(|owner| {
                    rules
                        .iter()
                        .find(|r| r.app_id == owner.bundle_id)
                        .is_some_and(|r| matches!(r.route(), AppRoute::Untouched | AppRoute::Muted))
                })
            })
            .map(|p| p.id)
            .collect();
        self.router.route(rules, &self.processes, sound)
    }

    pub fn update_sounds(&self, rules: &[AppRule], sound: impl Fn(&AppRule) -> ChainSound) {
        self.router.update_sounds(rules, sound);
    }

    // MARK: - Standby and health

    /// Call when a process started or stopped playing. Wakes the engine at once if there is something to process.
    pub fn activity_changed(&mut self, now: Instant) -> Option<EngineEvent> {
        self.activity.resync();
        self.update_standby(now)
    }

    /// Call about twice a second while running and every two seconds in standby.
    pub fn poll(&mut self, now: Instant) -> Option<EngineEvent> {
        match self.state {
            EngineState::Off => None,
            EngineState::Standby => {
                if now.duration_since(self.last_health) < HEALTH_INTERVAL {
                    return None;
                }
                // In case a notification was missed.
                self.last_health = now;
                self.activity_changed(now)
            }
            EngineState::Running => {
                self.update_standby(now).or_else(|| self.check_health(now)).or_else(|| self.check_signal(now))
            }
        }
    }

    fn update_standby(&mut self, now: Instant) -> Option<EngineEvent> {
        match (self.state, self.has_work()) {
            (EngineState::Standby, true) => {
                self.state = EngineState::Running;
                if let Err(error) = self.router.resume() {
                    return Some(EngineEvent::NeedsRestart(error.to_string()));
                }
                self.watch_from(now);
                Some(EngineEvent::StateChanged)
            }
            (EngineState::Running, true) => {
                self.idle_since = None;
                None
            }
            (EngineState::Running, false) => {
                let since = *self.idle_since.get_or_insert(now);
                if now.duration_since(since) < IDLE_DELAY {
                    return None;
                }
                self.router.suspend();
                self.state = EngineState::Standby;
                self.idle_since = None;
                self.signal.restart();
                Some(EngineEvent::StateChanged)
            }
            _ => None,
        }
    }

    fn check_health(&mut self, now: Instant) -> Option<EngineEvent> {
        if now.duration_since(self.last_health) < HEALTH_INTERVAL {
            return None;
        }
        self.last_health = now;
        self.activity.resync();
        let callbacks = self.processor().callback_count();
        let stalled = callbacks == self.last_callbacks;
        self.last_callbacks = callbacks;
        if stalled {
            return Some(EngineEvent::NeedsRestart("audio stopped flowing".into()));
        }
        let rate = nominal_sample_rate(self.device.as_ref()?.object);
        if rate > 0.0 && (rate - self.sample_rate).abs() > 1.0 {
            return Some(EngineEvent::NeedsRestart(format!("sample rate changed to {rate} Hz")));
        }
        None
    }

    fn check_signal(&mut self, now: Instant) -> Option<EngineEvent> {
        let level = self.router.processors().map(|p| p.current_input_level()).fold(0.0, f32::max);
        self.signal.update(now, self.has_work(), level).then_some(EngineEvent::SignalChanged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_only_a_problem_until_something_was_heard() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut signal = SignalWatch::default();
        assert!(!signal.update(at(0), true, 0.0) && !signal.update(at(19), true, 0.0));
        assert!(signal.update(at(20), true, 0.0) && signal.is_missing, "apps play and nothing arrives");
        assert!(signal.update(at(25), true, 0.1) && !signal.is_missing, "it arrives after all");
        assert!(!signal.update(at(26), true, 0.0) && !signal.update(at(300), true, 0.0), "a quiet video is fine");
        signal.restart();
        assert!(!signal.update(at(400), true, 0.0) && !signal.update(at(500), true, 0.0), "also after standby");
    }

    #[test]
    fn silence_while_nothing_plays_is_fine() {
        let start = Instant::now();
        let mut signal = SignalWatch::default();
        for seconds in 0..60 {
            assert!(!signal.update(start + Duration::from_secs(seconds), false, 0.0));
        }
    }
}
