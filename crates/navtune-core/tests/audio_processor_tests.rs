use std::collections::HashSet;
use std::f64::consts::PI;
use std::time::Instant;

use navtune_core::audio::{AudioProcessor, Biquad, ResponseTable, SpectrumAnalyzer, FFT_SIZE};
use navtune_core::model::{EQBand, EQMode, FilterKind, Preset, SoundSettings};

const SAMPLE_RATE: f64 = 48000.0;

fn render(processor: &AudioProcessor, frequency: f64, amplitude: f32, seconds: f64) -> f32 {
    const FRAMES: usize = 512;
    let mut input = vec![0.0f32; FRAMES * 2];
    let mut output = vec![0.0f32; FRAMES * 2];
    let blocks = (seconds * SAMPLE_RATE) as usize / FRAMES;
    let mut peak = 0.0f32;
    let mut n = 0usize;
    for block in 0..blocks {
        for f in 0..FRAMES {
            let v = amplitude * (2.0 * PI * frequency * n as f64 / SAMPLE_RATE).sin() as f32;
            input[f * 2] = v;
            input[f * 2 + 1] = v;
            n += 1;
        }
        processor.process(Some(&input), &mut output, FRAMES, 2);
        if block >= blocks / 2 {
            for &s in &output {
                assert!(s.is_finite());
                peak = peak.max(s.abs());
            }
        }
    }
    peak
}

fn make_processor(settings: &SoundSettings, bypass: bool) -> AudioProcessor {
    let p = AudioProcessor::new();
    p.prepare(SAMPLE_RATE);
    p.update(settings, bypass);
    p
}

fn db(ratio: f32) -> f64 {
    20.0 * (ratio as f64).log10()
}

#[test]
fn flat_settings_pass_signal_unchanged() {
    let peak = render(&make_processor(&SoundSettings::default(), false), 1000.0, 0.5, 2.0);
    assert!(db(peak / 0.5).abs() < 0.1);
}

#[test]
fn band_boost_matches_gain() {
    let mut s = SoundSettings::default();
    s.gains[5] = 6.0; // 1 kHz
    let peak = render(&make_processor(&s, false), 1000.0, 0.1, 2.0);
    assert!((db(peak / 0.1) - 6.0).abs() < 0.3);
}

#[test]
fn band_cut_does_not_affect_far_frequencies() {
    let mut s = SoundSettings::default();
    s.gains[0] = -12.0; // 32 Hz
    let peak = render(&make_processor(&s, false), 4000.0, 0.1, 2.0);
    assert!(db(peak / 0.1).abs() < 0.3);
}

#[test]
fn bass_shelf_boosts_lows() {
    let s = SoundSettings {
        bass: 6.0,
        ..Default::default()
    };
    let low = render(&make_processor(&s, false), 30.0, 0.1, 2.0);
    let high = render(&make_processor(&s, false), 5000.0, 0.1, 2.0);
    assert!((db(low / 0.1) - 6.0).abs() < 0.6);
    assert!(db(high / 0.1).abs() < 0.3);
}

#[test]
fn limiter_prevents_clipping() {
    let s = SoundSettings {
        boost: 12.0,
        gains: [12.0; 10],
        ..Default::default()
    };
    let peak = render(&make_processor(&s, false), 1000.0, 0.9, 2.0);
    assert!(peak <= 1.0);
}

#[test]
fn loudness_leveler_raises_quiet_audio() {
    let s = SoundSettings {
        loudness: 1.0,
        ..Default::default()
    };
    let peak = render(&make_processor(&s, false), 1000.0, 0.01, 4.0);
    assert!(peak > 0.01 * 1.5);
}

#[test]
fn mono_width_collapses_stereo() {
    let s = SoundSettings {
        width: 0.0,
        ..Default::default()
    };
    let peak = render(&make_processor(&s, false), 1000.0, 0.5, 2.0);
    assert!(db(peak / 0.5).abs() < 0.1);
}

#[test]
fn bypass_ignores_settings() {
    let mut s = SoundSettings::default();
    s.gains[5] = 12.0;
    let peak = render(&make_processor(&s, true), 1000.0, 0.5, 2.0);
    assert!(db(peak / 0.5).abs() < 0.01);
}

#[test]
fn presets_are_well_formed() {
    let built_ins = Preset::built_ins();
    let ids: HashSet<&str> = built_ins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(built_ins.len(), ids.len());
    assert_eq!(24, built_ins.len());
    for preset in built_ins {
        assert_eq!(10, preset.gains.len());
        assert!(preset.gains.iter().all(|g| g.abs() <= 12.0));
    }
}

#[test]
fn preset_headroom_matches_mac_app() {
    let find = |id: &str| Preset::built_ins().iter().find(|p| p.id == id).unwrap().preamp;
    assert_eq!(0.0, find("flat"));
    assert_eq!(-4.0, find("bass"));
    assert_eq!(-3.0, find("rock"));
    assert_eq!(-4.0, find("metal"));
    assert_eq!(-1.0, find("night"));
}

#[test]
fn settings_decode_with_missing_keys() {
    let s: SoundSettings =
        serde_json::from_str(r#"{"presetID":"rock","gains":[1,2,3,4,5,6,7,8,9,10]}"#).unwrap();
    assert_eq!("rock", s.preset_id);
    assert_eq!(1.0, s.width);
    assert_eq!(0.0, s.boost);
}

#[test]
fn old_settings_decode_as_graphic_mode() {
    let s: SoundSettings =
        serde_json::from_str(r#"{"presetID":"pop","gains":[0,0,0,0,0,0,0,0,0,0],"bass":2}"#)
            .unwrap();
    assert_eq!(EQMode::Graphic, s.mode);
    assert_eq!(SoundSettings::default_bands().len(), s.bands.len());
    assert_eq!(2.0, s.bass);
}

#[test]
fn wrong_gain_count_falls_back_to_flat() {
    let s: SoundSettings = serde_json::from_str(r#"{"gains":[1,2,3]}"#).unwrap();
    assert_eq!(10, s.gains.len());
    assert!(s.gains.iter().all(|&g| g == 0.0));
}

#[test]
fn mac_preset_files_import() {
    let json = r#"[{"bands":[{"enabled":true,"frequency":80,"gain":3.5,"id":"8F1C1E8B-2F0A-4C3B-9C1D-3A6E2B7F9D10","kind":"lowShelf","q":0.7071}],
      "gains":[1,2,3,4,5,6,7,8,9,10],"icon":"dial.medium","id":"user.ABC","name":"Tai nghe","preamp":-2}]"#;
    let presets: Vec<Preset> = serde_json::from_str(json).unwrap();
    assert_eq!(1, presets.len());
    let p = &presets[0];
    assert_eq!("Tai nghe", p.name);
    assert!(!p.is_built_in());
    assert_eq!(FilterKind::LowShelf, p.bands.as_ref().unwrap()[0].kind);
    assert_eq!(3.5, p.bands.as_ref().unwrap()[0].gain);

    let written = serde_json::to_string(&presets).unwrap();
    assert!(written.contains(r#""kind":"lowShelf""#));
    assert!(serde_json::to_string(&SoundSettings::default())
        .unwrap()
        .contains(r#""presetID""#));
    assert!(!written.contains("nameEN"));
}

#[test]
fn parametric_bell_boosts_its_frequency() {
    let s = SoundSettings {
        mode: EQMode::Parametric,
        bands: vec![EQBand {
            kind: FilterKind::Peak,
            frequency: 2000.0,
            gain: 6.0,
            q: 1.0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let at = render(&make_processor(&s, false), 2000.0, 0.1, 2.0);
    let away = render(&make_processor(&s, false), 100.0, 0.1, 2.0);
    assert!((db(at / 0.1) - 6.0).abs() < 0.3);
    assert!(db(away / 0.1).abs() < 0.3);
}

#[test]
fn low_cut_removes_rumble() {
    let s = SoundSettings {
        mode: EQMode::Parametric,
        bands: vec![EQBand {
            kind: FilterKind::LowCut,
            frequency: 200.0,
            q: Biquad::butterworth_q(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let low = render(&make_processor(&s, false), 30.0, 0.5, 2.0);
    let high = render(&make_processor(&s, false), 3000.0, 0.5, 2.0);
    assert!(db(low / 0.5) < -24.0);
    assert!(db(high / 0.5).abs() < 0.3);
}

#[test]
fn disabled_band_is_transparent() {
    let s = SoundSettings {
        mode: EQMode::Parametric,
        bands: vec![EQBand {
            kind: FilterKind::Peak,
            frequency: 1000.0,
            gain: 12.0,
            q: 1.0,
            enabled: false,
            ..Default::default()
        }],
        ..Default::default()
    };
    let peak = render(&make_processor(&s, false), 1000.0, 0.5, 2.0);
    assert!(db(peak / 0.5).abs() < 0.1);
}

#[test]
fn response_curve_matches_rendered_gain() {
    let mut s = SoundSettings::default();
    s.gains[3] = -6.0;
    let curve: f64 = AudioProcessor::filters(&s, SAMPLE_RATE)
        .iter()
        .map(|f| f.magnitude_db(250.0, SAMPLE_RATE))
        .sum();
    assert!((curve + 6.0).abs() < 0.1);
}

#[test]
fn response_table_matches_direct_evaluation() {
    let s = SoundSettings {
        gains: [3.0, -2.0, 4.0, 0.0, -6.0, 2.0, 0.0, 5.0, -3.0, 1.0],
        bass: 4.0,
        ..Default::default()
    };
    let filters = AudioProcessor::filters(&s, SAMPLE_RATE);
    let table = ResponseTable::new(SAMPLE_RATE, 40, 20.0, 20000.0);
    let fast = table.decibels(&filters, 0.0);
    for (i, &freq) in table.frequencies.iter().enumerate() {
        let direct: f64 = filters.iter().map(|f| f.magnitude_db(freq, SAMPLE_RATE)).sum();
        assert!((fast[i] - direct).abs() < 1e-6);
    }
}

#[test]
fn spectrum_analyzer_finds_tone() {
    let mut analyzer = SpectrumAnalyzer::new(64);
    let samples: Vec<f32> = (0..FFT_SIZE)
        .map(|i| (0.5 * (2.0 * PI * 1000.0 * i as f64 / SAMPLE_RATE).sin()) as f32)
        .collect();
    let bands = analyzer.analyze(&samples, SAMPLE_RATE);
    let loudest = bands
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert!((35..=37).contains(&loudest), "loudest band was {loudest}");
    assert!(bands[loudest] > 0.8);
    assert!(bands[5] < 0.3);
}

#[test]
fn reenabling_bypassed_processing_is_clean() {
    let mut s = SoundSettings::default();
    s.gains[0] = 12.0;
    let p = make_processor(&s, true);
    render(&p, 1000.0, 0.5, 0.5);
    p.update(&s, false);
    let peak = render(&p, 1000.0, 0.5, 1.0);
    assert!(peak <= 1.0);
}

#[test]
fn levels_are_reported_without_being_consumed() {
    let p = make_processor(&SoundSettings::default(), false);
    render(&p, 1000.0, 0.5, 0.5);
    let first = p.current_output_level();
    let second = p.current_output_level();
    assert!(first > 0.4);
    assert_eq!(first, second);
    assert!(p.current_input_level() > 0.4);
}

#[test]
fn prepare_rebuilds_coefficients_for_new_rate() {
    let mut s = SoundSettings::default();
    s.gains[5] = 6.0;
    let p = AudioProcessor::new();
    p.prepare(SAMPLE_RATE);
    p.update(&s, false);
    p.prepare(SAMPLE_RATE);
    let peak = render(&p, 1000.0, 0.1, 2.0);
    assert!((db(peak / 0.1) - 6.0).abs() < 0.3);
}

#[test]
fn silence_input_produces_silence() {
    let p = make_processor(
        &SoundSettings {
            boost: 12.0,
            loudness: 1.0,
            ..Default::default()
        },
        false,
    );
    let mut out = vec![1.0f32; 1024];
    p.process(None, &mut out, 512, 2);
    assert!(out.iter().all(|&v| v == 0.0));
}

#[test]
fn processing_is_far_faster_than_real_time() {
    let s = SoundSettings {
        gains: [3.0, -2.0, 4.0, 1.0, -6.0, 2.0, -1.0, 5.0, -3.0, 1.0],
        bass: 3.0,
        clarity: 2.0,
        width: 1.3,
        loudness: 0.5,
        boost: 3.0,
        ..Default::default()
    };
    let p = make_processor(&s, false);
    const FRAMES: usize = 512;
    let mut input = vec![0.0f32; FRAMES * 2];
    let mut output = vec![0.0f32; FRAMES * 2];
    for f in 0..FRAMES {
        let v = (0.3 * (2.0 * PI * 440.0 * f as f64 / SAMPLE_RATE).sin()) as f32;
        input[f * 2] = v;
        input[f * 2 + 1] = -v;
    }
    let seconds = 30.0;
    let blocks = (seconds * SAMPLE_RATE) as usize / FRAMES;
    let t0 = Instant::now();
    for _ in 0..blocks {
        p.process(Some(&input), &mut output, FRAMES, 2);
    }
    let used = t0.elapsed().as_secs_f64();
    eprintln!(
        "Rust DSP load: {:.4}% of one core ({:.2} us per 512-frame block)",
        used / seconds * 100.0,
        used / blocks as f64 * 1e6
    );
    assert!(output[0].is_finite());
    assert!(used / seconds < 0.5);
}

#[test]
fn vocal_presence_boosts_vocals_and_cleans_mud() {
    let s = SoundSettings {
        vocal: 1.0,
        ..Default::default()
    };
    let voice = render(&make_processor(&s, false), 2850.0, 0.1, 2.0);
    let mud = render(&make_processor(&s, false), 260.0, 0.1, 2.0);
    assert!(db(voice / 0.1) > 3.5, "voice presence should boost ~+4.8 dB");
    assert!(db(mud / 0.1) < -1.0, "mud cut should reduce ~-1.8 dB");
}

#[test]
fn analog_warmth_is_clean_and_zero_on_silence() {
    let s = SoundSettings {
        warmth: 0.75,
        ..Default::default()
    };
    let p = make_processor(&s, false);
    let mut out = vec![1.0f32; 1024];
    p.process(None, &mut out, 512, 2);
    assert!(out.iter().all(|&v| v == 0.0));

    let peak = render(&p, 100.0, 0.4, 2.0);
    assert!(peak > 0.25 && peak < 0.65);
}

#[test]
fn bass_mono_width_keeps_sub_bass_focused_and_widens_highs() {
    let s = SoundSettings {
        width: 1.8,
        ..Default::default()
    };
    let p = make_processor(&s, false);
    const FRAMES: usize = 512;
    let mut input = vec![0.0f32; FRAMES * 2];
    let mut output = vec![0.0f32; FRAMES * 2];

    // Pure side signal at 40 Hz (sub-bass) vs 2500 Hz (high)
    let mut measure_side = |freq: f64| -> f32 {
        let p = make_processor(&s, false);
        let mut max_side = 0.0f32;
        let mut n = 0usize;
        for blk in 0..80 {
            for f in 0..FRAMES {
                let v = 0.2 * (2.0 * PI * freq * n as f64 / SAMPLE_RATE).sin() as f32;
                input[f * 2] = v;
                input[f * 2 + 1] = -v;
                n += 1;
            }
            p.process(Some(&input), &mut output, FRAMES, 2);
            if blk >= 40 {
                for f in 0..FRAMES {
                    let side = ((output[f * 2] - output[f * 2 + 1]) * 0.5).abs();
                    max_side = max_side.max(side);
                }
            }
        }
        max_side
    };

    let sub_side = measure_side(35.0);
    let high_side = measure_side(2500.0);
    assert!(high_side > sub_side * 1.45, "highs should widen ({high_side}) while sub-bass stays focused ({sub_side})");
    let _ = p;
}

#[test]
fn soft_knee_limiter_reports_gain_reduction_under_heavy_boost() {
    let s = SoundSettings {
        boost: 12.0,
        ..Default::default()
    };
    let p = make_processor(&s, false);
    let peak = render(&p, 500.0, 0.8, 1.5);
    assert!(peak < 1.0);
    assert!(p.current_gain_reduction_db() > 1.0);
}
