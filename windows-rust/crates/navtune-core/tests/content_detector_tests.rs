use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use navtune_core::audio::detector::{all_labels, classify_scores};
use navtune_core::audio::yamnet::PATCH_SAMPLES;
use navtune_core::audio::{
    AudioProcessor, AutoPresetPolicy, ContentAnalyzer, ContentDetector, ContentKind, ContentResult,
    Resampler, YamNet,
};
use navtune_core::model::{Preset, SoundSettings};

fn classify(scores: &[(&str, f64)]) -> Option<ContentKind> {
    let map: HashMap<&str, f64> = scores.iter().copied().collect();
    classify_scores(|l| map.get(l).copied().unwrap_or(0.0)).0
}

fn classify_with_hint(scores: &[(&str, f64)]) -> (Option<ContentKind>, Option<ContentKind>) {
    let map: HashMap<&str, f64> = scores.iter().copied().collect();
    classify_scores(|l| map.get(l).copied().unwrap_or(0.0))
}

#[test]
fn classifies_like_mac_version() {
    assert_eq!(Some(ContentKind::Speech), classify(&[("Speech", 0.9), ("Music", 0.1)]));
    assert_eq!(Some(ContentKind::Rock), classify(&[("Music", 0.9), ("Electric guitar", 0.6)]));
    assert_eq!(Some(ContentKind::Electronic), classify(&[("Music", 0.9), ("Synthesizer", 0.5)]));
    assert_eq!(Some(ContentKind::Pop), classify(&[("Music", 0.8), ("Singing", 0.7)]));
    assert_eq!(None, classify(&[("Silence", 0.9)]));
    assert_eq!(Some(ContentKind::Pop), classify(&[("Speech", 0.8), ("Music", 0.4), ("Singing", 0.5)]));
    assert_eq!(Some(ContentKind::Rap), classify(&[("Music", 0.9), ("Hip hop music", 0.5), ("Speech", 0.3)]));
    assert_eq!(Some(ContentKind::Classical), classify(&[("Music", 0.9), ("Classical music", 0.4), ("Piano", 0.3)]));
    assert_eq!(
        Some(ContentKind::Rock),
        classify(&[
            ("Music", 0.91),
            ("Rock music", 0.05),
            ("Grunge", 0.03),
            ("Progressive rock", 0.03),
            ("Heavy metal", 0.03),
            ("Electric guitar", 0.03),
            ("Punk rock", 0.02),
        ])
    );
    assert_eq!(
        Some(ContentKind::Pop),
        classify(&[("Music", 0.9), ("Synthesizer", 0.05), ("Electronic music", 0.04)])
    );
}

fn feed_policy(policy: &mut AutoPresetPolicy, kinds: &[Option<ContentKind>]) -> Vec<Option<ContentKind>> {
    kinds.iter().map(|&k| policy.next(&ContentResult::new(k, ""))).collect()
}

#[test]
fn switches_after_three_in_a_row() {
    let mut policy = AutoPresetPolicy::new();
    assert_eq!(
        vec![None, None, Some(ContentKind::Speech)],
        feed_policy(&mut policy, &[Some(ContentKind::Speech), Some(ContentKind::Speech), Some(ContentKind::Speech)])
    );
    assert_eq!(
        vec![None, None, None, Some(ContentKind::Jazz)],
        feed_policy(&mut policy, &[Some(ContentKind::Jazz), None, Some(ContentKind::Jazz), Some(ContentKind::Jazz)])
    );
}

#[test]
fn holds_style_through_quieter_parts_of_song() {
    let mut policy = AutoPresetPolicy::new();
    let r = Some(ContentKind::Rock);
    let p = Some(ContentKind::Pop);
    let decisions = feed_policy(
        &mut policy,
        &[p, p, p, p, p, r, r, r, p, p, r, r, r, r, r, r, r, r, p, p, p, p, p, p, p, p, p, p, p, p, r, r],
    );
    let mut switches: Vec<ContentKind> = decisions.iter().copied().flatten().collect();
    switches.dedup();
    assert_eq!(vec![ContentKind::Rock], switches);
}

#[test]
fn lets_go_of_style_when_something_else_plays() {
    let r = Some(ContentKind::Rock);
    let p = Some(ContentKind::Pop);

    let mut policy = AutoPresetPolicy::new();
    feed_policy(&mut policy, &[r, r, r]);
    assert_eq!(
        Some(ContentKind::Piano),
        *feed_policy(&mut policy, &[Some(ContentKind::Piano), p, Some(ContentKind::Piano), Some(ContentKind::Piano)])
            .last()
            .unwrap()
    );
    assert_eq!(
        Some(ContentKind::Speech),
        *feed_policy(&mut policy, &[Some(ContentKind::Speech), Some(ContentKind::Speech), Some(ContentKind::Speech)])
            .last()
            .unwrap()
    );

    let mut policy = AutoPresetPolicy::new();
    feed_policy(&mut policy, &[r, r, r]);
    assert_eq!(
        None,
        policy.next(&ContentResult {
            kind: None,
            summary: "pause".into(),
            is_pause: true,
            hint: None
        })
    );
    assert_eq!(p, *feed_policy(&mut policy, &[p, p, p, p, p, p]).last().unwrap());

    let mut policy = AutoPresetPolicy::new();
    feed_policy(&mut policy, &[r, r, r]);
    let decisions = feed_policy(&mut policy, &[p; 30]);
    let switched_at = decisions.iter().position(|&d| d == p).unwrap();
    assert!((AutoPresetPolicy::POP_TO_RELEASE..=26).contains(&switched_at));

    let mut policy = AutoPresetPolicy::new();
    let e = Some(ContentKind::Electronic);
    feed_policy(&mut policy, &[e, e, e]);
    for _ in 0..40 {
        let res = ContentResult {
            kind: p,
            summary: String::new(),
            is_pause: false,
            hint: e,
        };
        assert_eq!(None, policy.next(&res));
    }
}

#[test]
fn holds_speech_through_music_bed() {
    assert_eq!(Some(ContentKind::Speech), classify(&[("Speech", 0.86), ("Music", 0.27)]));
    let (k, hint) = classify_with_hint(&[("Speech", 0.43), ("Music", 0.46)]);
    assert_eq!(Some(ContentKind::Pop), k);
    assert_eq!(Some(ContentKind::Speech), hint);
    let (_, hint2) = classify_with_hint(&[("Speech", 0.30), ("Music", 0.90), ("Singing", 0.40)]);
    assert_eq!(None, hint2);

    let mut policy = AutoPresetPolicy::new();
    let s = Some(ContentKind::Speech);
    let p = Some(ContentKind::Pop);
    assert_eq!(s, *feed_policy(&mut policy, &[s, s, s]).last().unwrap());
    for _ in 0..40 {
        let res = ContentResult {
            kind: p,
            summary: String::new(),
            is_pause: false,
            hint: s,
        };
        assert_eq!(None, policy.next(&res));
    }
    let song = feed_policy(&mut policy, &[p; 20]);
    let switched_at = song.iter().position(|&d| d == p).unwrap();
    assert!((AutoPresetPolicy::SPEECH_TO_RELEASE..=14).contains(&switched_at));
}

#[test]
fn every_label_and_preset_exists() {
    let model = YamNet::load().unwrap();
    for label in all_labels() {
        assert!(model.index_of(label).is_some(), "Missing label: {label}");
    }
    for kind in ContentKind::ALL {
        assert!(Preset::built_ins().iter().any(|p| p.id == kind.preset_id()));
    }
}

fn signal(name: &str) -> Vec<f32> {
    let mut x = vec![0.0f32; PATCH_SAMPLES];
    let mut state = 12345i64;
    for (n, dst) in x.iter_mut().enumerate() {
        let v = match name {
            "Sine440" => 0.5 * (2.0 * PI * 440.0 * n as f64 / 16000.0).sin(),
            "Noise" => {
                state = (state * 1103515245 + 12345) % 2147483648;
                (state as f64 / 2147483648.0 * 2.0 - 1.0) * 0.3
            }
            _ => {
                let mut s = 0.0;
                for k in 1..=20 {
                    s += 0.3 / k as f64 * (2.0 * PI * 220.0 * k as f64 * n as f64 / 16000.0).sin();
                }
                s * (0.5 + 0.5 * (2.0 * PI * 3.0 * n as f64 / 16000.0).sin())
            }
        };
        *dst = v as f32;
    }
    x
}

#[test]
fn yamnet_log_mel_and_scores_match_reference() {
    let mut model = YamNet::load().unwrap();

    let mel_cases = [
        ("Sine440", -4.210294, -0.360397, -5.130275, -6.899401),
        ("Noise", 0.683369, -0.172508, 0.962463, 2.620111),
        ("Buzz", 0.806158, -0.372978, -0.122702, -6.901283),
    ];
    for (name, f0, f10, f50, f95) in mel_cases {
        let features = model.log_mel(&signal(name));
        assert!((features[0 * 64 + 0] as f64 - f0).abs() < 0.001, "{name} f0");
        assert!((features[10 * 64 + 5] as f64 - f10).abs() < 0.001, "{name} f10");
        assert!((features[50 * 64 + 20] as f64 - f50).abs() < 0.001, "{name} f50");
        assert!((features[95 * 64 + 63] as f64 - f95).abs() < 0.001, "{name} f95");
    }

    let score_cases: [(&str, [usize; 5], [f32; 5]); 3] = [
        ("Sine440", [383, 387, 382, 388, 512], [0.996596, 0.989959, 0.977477, 0.966491, 0.047968]),
        ("Noise", [287, 282, 514, 291, 447], [0.655641, 0.475688, 0.245613, 0.156607, 0.154301]),
        ("Buzz", [132, 133, 153, 154, 147], [0.795101, 0.194143, 0.192394, 0.163928, 0.088475]),
    ];
    for (name, classes, expected) in score_cases {
        let t0 = Instant::now();
        let scores = model.classify(&signal(name));
        eprintln!("YAMNet classify({name}): {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
        let mut idxs: Vec<usize> = (0..scores.len()).collect();
        idxs.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        assert_eq!(&classes[..], &idxs[..5], "top classes mismatch for {name}");
        for i in 0..5 {
            assert!(
                (scores[classes[i]] - expected[i]).abs() < 0.002,
                "{name} class {} got {} expected {}",
                classes[i],
                scores[classes[i]],
                expected[i]
            );
        }
    }

    let silence_scores = model.classify(&vec![0.0f32; PATCH_SAMPLES]);
    let best = silence_scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert_eq!("Silence", model.class_names()[best]);
}

#[test]
fn resampler_matches_reference() {
    for rate in [48000usize, 44100, 96000, 22050] {
        let mut r = Resampler::new(rate, 16000);
        let input: Vec<f32> = (0..rate)
            .map(|n| (0.5 * (2.0 * PI * 1000.0 * n as f64 / rate as f64).sin()) as f32)
            .collect();
        let mut out = vec![0.0f32; r.max_output(input.len())];
        let count = r.process(&input, &mut out);
        assert!((15800..=16000).contains(&count));
        for n in 200..count {
            let expected = 0.5 * (2.0 * PI * 1000.0 * n as f64 / 16000.0).sin();
            assert!((out[n] as f64 - expected).abs() < 0.002);
        }
    }

    let mut r = Resampler::new(48000, 16000);
    let input: Vec<f32> = (0..48000)
        .map(|n| (0.5 * (2.0 * PI * 9500.0 * n as f64 / 48000.0).sin()) as f32)
        .collect();
    let mut out = vec![0.0f32; r.max_output(input.len())];
    let count = r.process(&input, &mut out);
    let rms = (out[200..count].iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>()
        / (count - 200) as f64)
        .sqrt();
    assert!(rms < 0.001, "9.5 kHz leaked at {rms}");

    let input: Vec<f32> = (0..30000).map(|n| (n as f64 * 0.37).sin() as f32 * 0.4).collect();
    let mut whole = Resampler::new(44100, 16000);
    let mut expected = vec![0.0f32; whole.max_output(input.len())];
    let expected_count = whole.process(&input, &mut expected);

    let mut chunked = Resampler::new(44100, 16000);
    let mut actual = Vec::new();
    let mut buf = vec![0.0f32; chunked.max_output(2000)];
    let mut at = 0;
    let mut rng = 7u64;
    while at < input.len() {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let size = (1 + (rng >> 33) as usize % 1999).min(input.len() - at);
        let count = chunked.process(&input[at..at + size], &mut buf);
        actual.extend_from_slice(&buf[..count]);
        at += size;
    }
    assert_eq!(expected_count, actual.len());
    for i in 0..expected_count {
        assert!((expected[i] - actual[i]).abs() < 1e-6);
    }
}

#[test]
fn analyzer_reports_and_detector_thread_works() {
    let mut model = YamNet::load().unwrap();
    let mut analyzer = ContentAnalyzer::new(&model, 48000);
    let tone = signal("Buzz");
    let stream: Vec<f32> = (0..4 * 48000).map(|i| tone[(i / 3) % tone.len()]).collect();
    let mut results = Vec::new();
    for chunk in stream.chunks(480) {
        results.extend(analyzer.feed(&mut model, chunk));
    }
    assert_eq!(2, results.len());
    assert!(results.iter().all(|r| r.kind.is_some()));
    assert!(results[0].summary.contains("Music"));

    let mut silence_analyzer = ContentAnalyzer::new(&model, 44100);
    let s_res = silence_analyzer.feed(&mut model, &vec![0.0f32; 4 * 44100]);
    assert!(!s_res.is_empty());
    assert!(s_res.iter().all(|r| r.kind.is_none()));

    // Threaded detector test
    let processor = Arc::new(AudioProcessor::new());
    processor.prepare(48000.0);
    processor.update(&SoundSettings::default(), false);
    let detector = ContentDetector::new();
    let received: Arc<Mutex<Vec<(u64, ContentResult)>>> = Arc::new(Mutex::new(Vec::new()));
    let recv_cb = received.clone();
    detector.set_callbacks(
        Arc::new(move |g, r| recv_cb.lock().unwrap().push((g, r))),
        Arc::new(|_| {}),
    );

    let mut played = 0usize;
    let mut packet = vec![0.0f32; 2 * 480];
    let mut output = vec![0.0f32; 2 * 480];
    let mut play = |seconds: f64| {
        let t0 = Instant::now();
        let packets = (seconds * 100.0) as usize;
        for p in 0..packets {
            for f in 0..480 {
                let v = tone[((played + f) / 3) % tone.len()];
                packet[2 * f] = v;
                packet[2 * f + 1] = v;
            }
            played += 480;
            processor.process(Some(&packet), &mut output, 480, 2);
            while t0.elapsed().as_secs_f64() * 1000.0 < p as f64 * 10.0 / 3.0 {
                thread::sleep(Duration::from_millis(1));
            }
        }
    };

    let gen1 = detector.start(processor.clone());
    play(4.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while received.lock().unwrap().len() < 2 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    {
        let r = received.lock().unwrap();
        assert!(r.len() >= 2, "got {} results", r.len());
        assert!(r.iter().all(|(g, _)| *g == gen1));
        assert!(r.iter().all(|(_, res)| res.kind.is_some()));
    }

    detector.set_paused(true);
    thread::sleep(Duration::from_millis(300));
    received.lock().unwrap().clear();
    play(3.0);
    thread::sleep(Duration::from_millis(500));
    assert!(received.lock().unwrap().is_empty());

    detector.set_paused(false);
    detector.stop(true);
    play(3.0);
    thread::sleep(Duration::from_millis(500));
    assert!(received.lock().unwrap().is_empty());
    let gen2 = detector.start(processor.clone());
    assert_ne!(gen1, gen2);
    detector.dispose();
}

#[test]
fn detector_hears_unprocessed_input() {
    let processor = AudioProcessor::new();
    processor.prepare(48000.0);
    let s = SoundSettings {
        preamp: 6.0,
        boost: 6.0,
        ..Default::default()
    };
    processor.update(&s, false);
    let mut input = vec![0.0f32; 2 * 480];
    for f in 0..480 {
        input[2 * f] = 0.5;
        input[2 * f + 1] = 0.1;
    }
    let mut output = vec![0.0f32; input.len()];
    let mut pos = processor.input_write_position();
    processor.process(Some(&input), &mut output, 480, 2);

    let mut heard = vec![0.0f32; 1000];
    let count = processor.read_input(&mut pos, &mut heard);
    assert_eq!(480, count);
    assert!(heard[..count].iter().all(|&v| (v - 0.3).abs() < 1e-6));
    assert_eq!(0, processor.read_input(&mut pos, &mut heard));
    assert!((output[2 * 479] - 0.5).abs() > 0.05);
}
