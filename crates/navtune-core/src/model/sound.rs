use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::audio::biquad::Biquad;
use crate::model::l10n::tr;
use crate::model::preset::Preset;

pub const BAND_COUNT: usize = 10;
pub const MAX_PARAMETRIC_BANDS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum EQMode {
    #[default]
    Graphic,
    Parametric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FilterKind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
}

impl FilterKind {
    pub const ALL: [FilterKind; 5] = [
        FilterKind::Peak,
        FilterKind::LowShelf,
        FilterKind::HighShelf,
        FilterKind::LowCut,
        FilterKind::HighCut,
    ];

    pub fn title(self) -> &'static str {
        match self {
            FilterKind::Peak => tr("Chuông (Peak)", "Bell (Peak)"),
            FilterKind::LowShelf => tr("Kệ trầm (Low shelf)", "Low shelf"),
            FilterKind::HighShelf => tr("Kệ cao (High shelf)", "High shelf"),
            FilterKind::LowCut => tr("Cắt trầm (Low cut)", "Low cut"),
            FilterKind::HighCut => tr("Cắt cao (High cut)", "High cut"),
        }
    }

    pub fn has_gain(self) -> bool {
        !matches!(self, FilterKind::LowCut | FilterKind::HighCut)
    }
}

fn default_uuid() -> Uuid {
    Uuid::new_v4()
}
fn default_freq() -> f64 {
    1000.0
}
fn default_q() -> f64 {
    1.0
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EQBand {
    #[serde(default = "default_uuid")]
    pub id: Uuid,
    #[serde(default)]
    pub kind: FilterKind,
    #[serde(default = "default_freq")]
    pub frequency: f64,
    #[serde(default)]
    pub gain: f32,
    #[serde(default = "default_q")]
    pub q: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for EQBand {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: FilterKind::Peak,
            frequency: 1000.0,
            gain: 0.0,
            q: 1.0,
            enabled: true,
        }
    }
}

impl EQBand {
    pub fn to_biquad(&self, sample_rate: f64) -> Biquad {
        if !self.enabled {
            return Biquad::IDENTITY;
        }
        let gain_db = self.gain as f64;
        match self.kind {
            FilterKind::Peak => Biquad::peaking(self.frequency, gain_db, self.q, sample_rate),
            FilterKind::LowShelf => Biquad::low_shelf(self.frequency, gain_db, sample_rate, Some(self.q)),
            FilterKind::HighShelf => Biquad::high_shelf(self.frequency, gain_db, sample_rate, Some(self.q)),
            FilterKind::LowCut => Biquad::high_pass(self.frequency, sample_rate, Some(self.q)),
            FilterKind::HighCut => Biquad::low_pass(self.frequency, sample_rate, Some(self.q)),
        }
    }
}

fn default_preset_id() -> String {
    "flat".to_string()
}

fn default_gains() -> [f32; BAND_COUNT] {
    [0.0; BAND_COUNT]
}

fn default_width() -> f32 {
    1.0
}

fn deserialize_gains<'de, D>(deserializer: D) -> Result<[f32; BAND_COUNT], D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Vec<f32>>::deserialize(deserializer)?;
    if let Some(v) = opt {
        if v.len() == BAND_COUNT {
            let mut arr = [0.0f32; BAND_COUNT];
            arr.copy_from_slice(&v);
            return Ok(arr);
        }
    }
    Ok([0.0; BAND_COUNT])
}

fn deserialize_bands<'de, D>(deserializer: D) -> Result<Vec<EQBand>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Vec<Option<EQBand>>>::deserialize(deserializer)?;
    match opt {
        Some(list) => Ok(list
            .into_iter()
            .flatten()
            .take(MAX_PARAMETRIC_BANDS)
            .collect()),
        None => Ok(SoundSettings::default_bands()),
    }
}

fn deserialize_preset_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_else(default_preset_id))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundSettings {
    #[serde(rename = "presetID", default = "default_preset_id", deserialize_with = "deserialize_preset_id")]
    pub preset_id: String,
    #[serde(default)]
    pub mode: EQMode,
    #[serde(default = "default_gains", deserialize_with = "deserialize_gains")]
    pub gains: [f32; BAND_COUNT],
    #[serde(default = "SoundSettings::default_bands", deserialize_with = "deserialize_bands")]
    pub bands: Vec<EQBand>,
    #[serde(default)]
    pub preamp: f32,
    #[serde(default)]
    pub bass: f32,
    #[serde(default)]
    pub clarity: f32,
    #[serde(default = "default_width")]
    pub width: f32,
    #[serde(default)]
    pub loudness: f32,
    #[serde(default)]
    pub boost: f32,
    /// Studio vocal presence & low-mid mud cleanup (0.0..=1.0).
    #[serde(default)]
    pub vocal: f32,
    /// Analog tube harmonic warmth & psychoacoustic sub-bass harmonics (0.0..=1.0).
    #[serde(default)]
    pub warmth: f32,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            preset_id: default_preset_id(),
            mode: EQMode::Graphic,
            gains: [0.0; BAND_COUNT],
            bands: Self::default_bands(),
            preamp: 0.0,
            bass: 0.0,
            clarity: 0.0,
            width: 1.0,
            loudness: 0.0,
            boost: 0.0,
            vocal: 0.0,
            warmth: 0.0,
        }
    }
}

impl SoundSettings {
    pub fn default_bands() -> Vec<EQBand> {
        let bw = Biquad::butterworth_q();
        vec![
            EQBand { kind: FilterKind::LowShelf, frequency: 80.0, q: bw, ..Default::default() },
            EQBand { kind: FilterKind::Peak, frequency: 250.0, q: 1.0, ..Default::default() },
            EQBand { kind: FilterKind::Peak, frequency: 1000.0, q: 1.0, ..Default::default() },
            EQBand { kind: FilterKind::Peak, frequency: 3000.0, q: 1.0, ..Default::default() },
            EQBand { kind: FilterKind::Peak, frequency: 6000.0, q: 1.2, ..Default::default() },
            EQBand { kind: FilterKind::HighShelf, frequency: 10000.0, q: bw, ..Default::default() },
        ]
    }

    /// Takes over the preset's curve and leaves the effects alone.
    pub fn apply_preset(&mut self, preset: &Preset) {
        self.preset_id = preset.id.clone();
        self.gains = preset.gains_array();
        self.preamp = preset.preamp;
        self.mode = EQMode::Graphic;
        if let Some(bands) = &preset.bands {
            self.mode = EQMode::Parametric;
            self.bands = bands.clone();
        }
    }

    pub fn reset_effects(&mut self) {
        self.bass = 0.0;
        self.clarity = 0.0;
        self.width = 1.0;
        self.loudness = 0.0;
        self.boost = 0.0;
        self.vocal = 0.0;
        self.warmth = 0.0;
    }

    /// Applies curated studio audiophile enhancement (punchy bass, crisp air, forward vocals,
    /// silky analog warmth, and natural 3D soundstage).
    pub fn apply_studio_enhance(&mut self) {
        self.bass = 2.5;
        self.clarity = 2.0;
        self.vocal = 0.40;
        self.warmth = 0.35;
        self.width = 1.20;
        self.loudness = 0.25;
        self.boost = 0.0;
    }
}
