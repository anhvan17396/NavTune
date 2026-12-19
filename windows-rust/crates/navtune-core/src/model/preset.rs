use std::sync::OnceLock;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::l10n::tr;
use crate::model::sound::{EQBand, BAND_COUNT};

pub const USER_PREFIX: &str = "user.";
pub const CUSTOM_ID: &str = "custom";

fn default_icon() -> String {
    "star".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub gains: Vec<f32>,
    #[serde(default)]
    pub preamp: f32,
    #[serde(rename = "nameEN", default, skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bands: Option<Vec<EQBand>>,
}

impl Preset {
    pub fn is_built_in(&self) -> bool {
        !self.id.starts_with(USER_PREFIX)
    }

    pub fn is_parametric(&self) -> bool {
        self.bands.is_some()
    }

    pub fn display_name(&self) -> &str {
        tr(&self.name, self.name_en.as_deref().unwrap_or(&self.name))
    }

    pub fn gains_array(&self) -> [f32; BAND_COUNT] {
        let mut out = [0.0f32; BAND_COUNT];
        for (i, &g) in self.gains.iter().take(BAND_COUNT).enumerate() {
            out[i] = g;
        }
        out
    }

    pub fn user(name: String, gains: &[f32; BAND_COUNT], preamp: f32, bands: Option<Vec<EQBand>>) -> Self {
        Self {
            id: format!("{}{}", USER_PREFIX, Uuid::new_v4().to_string().to_uppercase()),
            name,
            icon: if bands.is_none() { "star" } else { "dial.medium" }.to_string(),
            gains: gains.to_vec(),
            preamp,
            name_en: None,
            bands,
        }
    }

    fn built_in(id: &str, name: &str, name_en: &str, icon: &str, gains: [f32; BAND_COUNT]) -> Self {
        let boost = gains.iter().copied().fold(0.0f32, f32::max);
        let rounded = (boost * 0.6).round();
        let preamp = if rounded == 0.0 { 0.0 } else { -rounded };
        Self {
            id: id.to_string(),
            name: name.to_string(),
            icon: icon.to_string(),
            gains: gains.to_vec(),
            preamp,
            name_en: Some(name_en.to_string()),
            bands: None,
        }
    }

    pub fn built_ins() -> &'static [Preset] {
        static BUILT_INS: OnceLock<Vec<Preset>> = OnceLock::new();
        BUILT_INS.get_or_init(|| {
            vec![
                Self::built_in("flat", "Gốc", "Flat", "minus", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                Self::built_in("vpop", "V-Pop", "V-Pop", "music.mic", [1.0, 2.0, 2.0, 1.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0]),
                Self::built_in("pop", "Pop", "Pop", "star", [-1.0, 1.0, 3.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0]),
                Self::built_in("ballad", "Ballad", "Ballad", "music.note", [2.0, 2.0, 1.0, 0.0, 1.0, 2.0, 2.0, 1.0, 1.0, 1.0]),
                Self::built_in("bolero", "Bolero / Trữ tình", "Bolero", "heart", [2.0, 2.0, 1.0, 0.0, 1.0, 2.0, 3.0, 2.0, 1.0, 0.0]),
                Self::built_in("rock", "Rock", "Rock", "guitars", [5.0, 4.0, 3.0, 1.0, -1.0, -1.0, 1.0, 3.0, 4.0, 5.0]),
                Self::built_in("metal", "Metal", "Metal", "flame", [6.0, 5.0, 2.0, 0.0, -2.0, -1.0, 2.0, 4.0, 5.0, 5.0]),
                Self::built_in("edm", "EDM", "EDM", "bolt", [6.0, 5.0, 3.0, 0.0, -1.0, 0.0, 1.0, 2.0, 4.0, 5.0]),
                Self::built_in("dance", "Dance / Remix", "Dance / Remix", "figure.dance", [5.0, 4.0, 2.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0, 4.0]),
                Self::built_in("rap", "Rap / Hip-hop", "Rap / Hip-hop", "mic", [6.0, 5.0, 3.0, 1.0, -1.0, -1.0, 1.0, 1.0, 2.0, 3.0]),
                Self::built_in("rnb", "R&B", "R&B", "music.quarternote.3", [4.0, 5.0, 3.0, 1.0, -1.0, 0.0, 1.0, 1.0, 2.0, 3.0]),
                Self::built_in("kpop", "K-Pop", "K-Pop", "sparkles", [3.0, 3.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0]),
                Self::built_in("lofi", "Lo-fi / Chill", "Lo-fi / Chill", "cloud.moon", [3.0, 3.0, 2.0, 1.0, 0.0, -1.0, -2.0, -2.0, -3.0, -4.0]),
                Self::built_in("jazz", "Jazz", "Jazz", "music.note.list", [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0]),
                Self::built_in("classical", "Cổ điển", "Classical", "building.columns", [4.0, 3.0, 2.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0]),
                Self::built_in("acoustic", "Acoustic", "Acoustic", "leaf", [3.0, 3.0, 2.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 1.0]),
                Self::built_in("piano", "Piano", "Piano", "pianokeys", [2.0, 1.0, 0.0, 1.0, 2.0, 1.0, 2.0, 3.0, 2.0, 1.0]),
                Self::built_in("vocal", "Giọng hát", "Vocal", "person.wave.2", [-2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
                Self::built_in("bass", "Tăng Bass", "Bass Boost", "speaker.wave.3", [7.0, 6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                Self::built_in("treble", "Tăng Treble", "Treble Boost", "waveform.path", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0]),
                Self::built_in("movie", "Xem phim", "Movies", "film", [4.0, 3.0, 1.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0]),
                Self::built_in("game", "Chơi game", "Gaming", "gamecontroller", [3.0, 2.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 2.0, 1.0]),
                Self::built_in("podcast", "Podcast / Lời nói", "Podcast / Speech", "waveform", [-4.0, -2.0, 0.0, 2.0, 3.0, 3.0, 2.0, 1.0, 0.0, -2.0]),
                Self::built_in("night", "Nghe đêm", "Late Night", "moon.stars", [-3.0, -2.0, -1.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -2.0]),
            ]
        })
    }
}
