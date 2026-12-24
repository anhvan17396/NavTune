//! Made-up data for screenshots and tests.

use std::f32::consts::PI;
use std::sync::{Arc, OnceLock};

use navtune_core::audio::{AudioDevice, DeviceTransport, MediaInfo, SPECTRUM_BAND_COUNT};
use navtune_core::model::app_rule::AppMode;
use navtune_core::model::{AppRule, tr};

use super::{AppEntry, AppState};

type Bands = [f32; SPECTRUM_BAND_COUNT];

impl AppState {
    pub(super) fn fill_with_samples(&mut self) {
        let device = |id: &str, name: &str, transport| AudioDevice {
            object: 0,
            id: id.into(),
            name: name.into(),
            transport,
        };
        self.devices = vec![
            device("airpods", "AirPods Pro", DeviceTransport::Bluetooth),
            device("display", "LG UltraFine", DeviceTransport::DisplayPort),
            device("built-in", tr("Loa Mac mini", "Mac mini Speakers"), DeviceTransport::BuiltIn),
            device("usb", "Scarlett 2i2 USB", DeviceTransport::Usb),
        ];
        self.active_device = Some(self.devices[0].clone());

        let app = |app_id: &str, name: &str, path: &str, is_playing| AppEntry {
            app_id: app_id.into(),
            name: name.into(),
            path: Some(path.into()),
            is_playing,
            is_running: true,
            rule: AppRule::new(app_id, name),
        };
        self.apps = vec![
            app("com.apple.Safari", "Safari", "/Applications/Safari.app", true),
            app("com.apple.Music", tr("Nhạc", "Music"), "/System/Applications/Music.app", true),
            app("com.obsproject.obs-studio", "OBS Studio", "/Applications/OBS.app", true),
            app("com.apple.FaceTime", "FaceTime", "/System/Applications/FaceTime.app", false),
        ];
        self.apps[1].rule.mode = AppMode::Preset;
        self.apps[1].rule.preset_id = "vpop".into();
        self.apps[1].rule.volume = 0.85;
        self.apps[2].rule.muted = true;
        self.config.app_rules = self.apps.iter().map(|a| a.rule.clone()).filter(|r| !r.is_neutral()).collect();

        self.media = Some(MediaInfo {
            title: "Chúng Ta Của Tương Lai".into(),
            artist: "Sơn Tùng M-TP".into(),
            source: "Spotify".into(),
            source_id: "com.spotify.client".into(),
            is_playing: true,
            thumbnail: Some(Arc::new(sample_cover())),
        });
        self.media_revision = 1;
    }
}

pub(super) fn sample_bands() -> (&'static Bands, &'static Bands) {
    static BANDS: OnceLock<(Bands, Bands)> = OnceLock::new();
    let (bands, peaks) = BANDS.get_or_init(|| {
        let bands: Bands = std::array::from_fn(|i| {
            let t = i as f32 / (SPECTRUM_BAND_COUNT - 1) as f32;
            let envelope = (1.0 - (t - 0.25).abs() * 0.95).clamp(0.18, 1.0);
            let wave = 0.50 + 0.22 * (i as f32 * 0.47 + 0.3).sin() + 0.14 * (i as f32 * 1.08).cos();
            (envelope * wave).clamp(0.10, 0.92)
        });
        (bands, bands.map(|b| (b + 0.07).min(0.98)))
    });
    (bands, peaks)
}

pub(super) fn sample_waveform(samples: &mut [f32]) {
    let count = samples.len() as f32;
    for (i, sample) in samples.iter_mut().enumerate() {
        let t = i as f32 / count;
        *sample = (t * 18.0).sin() * 0.55 + (t * 41.0).cos() * 0.25;
    }
}

/// An evening sky with a big sun over the sea, as a BMP file.
fn sample_cover() -> Vec<u8> {
    const SIDE: usize = 160;
    let mut file = Vec::with_capacity(54 + SIDE * SIDE * 4);
    file.extend(b"BM");
    for value in [54 + SIDE as u32 * SIDE as u32 * 4, 0, 54, 40, SIDE as u32, (SIDE as u32).wrapping_neg()] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 32, 0]); // one plane, 32 bits per pixel
    file.extend([0; 24]);

    for y in 0..SIDE {
        for x in 0..SIDE {
            let (x, y) = ((x as f32 + 0.5) / SIDE as f32, (y as f32 + 0.5) / SIDE as f32);
            let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
                std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
            };
            let mut color = mix([22.0, 44.0, 150.0], [226.0, 84.0, 170.0], y * 1.25 + (x - 0.5) * 0.35);
            let aurora = (-((y - 0.2 - 0.07 * (x * 4.5).sin()) * 9.0).powi(2)).exp();
            color = mix(color, [70.0, 226.0, 246.0], aurora * (1.0 - x) * 0.8);

            let distance = (x - 0.5).hypot(y - 0.44);
            let halo = (1.0 - (distance - 0.2).max(0.0) / 0.4).max(0.0).powf(2.4);
            color = mix(color, [255.0, 140.0, 196.0], halo * 0.55);
            let sun = mix([255.0, 232.0, 190.0], [255.0, 96.0, 150.0], (y - 0.24) / 0.4);
            color = mix(color, sun, (0.235 - distance) * SIDE as f32 + 0.5);

            if y > 0.66 {
                let depth = (y - 0.66) / 0.34;
                let glitter = (1.0 - (x - 0.5).abs() / (0.3 - depth * 0.1)).max(0.0);
                let waves = ((y * 95.0 + (x * 6.0 * PI).sin()).sin() * 0.5 + 0.5).powi(2);
                color = mix([34.0, 24.0, 92.0], [255.0, 150.0, 190.0], glitter * waves * 0.9 + 0.12 * (1.0 - depth));
            }
            let [r, g, b] = color.map(|v| v.clamp(0.0, 255.0) as u8);
            file.extend([b, g, r, 255]);
        }
    }
    file
}
