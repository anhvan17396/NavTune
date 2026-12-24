//! Reads the settings of NavTune 1.0–1.3 (the Swift version), which lived in the app's user defaults.
//! They are only read, so going back to the old version still works.

use std::collections::HashMap;

use objc2_foundation::{NSData, NSNumber, NSString, NSUserDefaults};
use serde::Deserialize;

use crate::model::app_rule::{AppMode, AppRule, MAX_APP_VOLUME};
use crate::model::preset::Preset;
use crate::model::settings::AppConfig;
use crate::model::sound::{EQMode, SoundSettings};

const DOMAIN: &str = "vn.navtools.navtune";
const SOUND_PREFIX: &str = "settings.";

enum Value {
    Flag(bool),
    Text(String),
    Json(Vec<u8>),
}

type Defaults = HashMap<String, Value>;

/// The old settings, or `None` if this Mac never finished setting up the old version.
pub fn import() -> Option<AppConfig> {
    let domain = NSUserDefaults::standardUserDefaults().persistentDomainForName(&NSString::from_str(DOMAIN))?;
    let mut defaults = Defaults::new();
    let (keys, values) = domain.to_vecs();
    for (key, value) in keys.iter().zip(values) {
        let value = if let Some(text) = value.downcast_ref::<NSString>() {
            Value::Text(text.to_string())
        } else if let Some(data) = value.downcast_ref::<NSData>() {
            Value::Json(data.to_vec())
        } else if let Some(number) = value.downcast_ref::<NSNumber>() {
            Value::Flag(number.as_bool())
        } else {
            continue;
        };
        defaults.insert(key.to_string(), value);
    }
    convert(&defaults)
}

fn convert(defaults: &Defaults) -> Option<AppConfig> {
    let flag = |key: &str| match defaults.get(key) {
        Some(Value::Flag(value)) => Some(*value),
        _ => None,
    };
    let text = |key: &str| match defaults.get(key) {
        Some(Value::Text(value)) => Some(value.clone()),
        _ => None,
    };
    if !flag("hasOnboarded")? {
        return None;
    }
    let mut config = AppConfig {
        has_onboarded: true,
        is_on: flag("isOn").unwrap_or(true),
        preferred_device_id: text("preferredDeviceUID"),
        per_device_profiles: flag("perDeviceProfiles").unwrap_or(true),
        show_in_dock: flag("showInDock").unwrap_or(false),
        auto_preset: flag("autoPreset").unwrap_or(false),
        user_presets: json::<Vec<Preset>>(defaults, "userPresets").unwrap_or_default(),
        app_rules: json::<Vec<OldRule>>(defaults, "appRules")
            .unwrap_or_default()
            .into_iter()
            .map(AppRule::from)
            .collect(),
        ..AppConfig::default()
    };
    if let Some(language) = text("language") {
        config.language = language;
    }
    for key in defaults.keys() {
        if let Some(device) = key.strip_prefix(SOUND_PREFIX)
            && let Some(mut sound) = json(defaults, key)
        {
            finish_interrupted_change(&mut sound, &config.user_presets);
            config.sound.insert(device.to_string(), sound);
        }
    }
    Some(config)
}

/// The old version could save a curve that was still on its way to an automatically chosen preset. It marked every
/// curve changed by hand as custom, so one that differs from the preset it names never got there.
fn finish_interrupted_change(sound: &mut SoundSettings, user_presets: &[Preset]) {
    let preset = Preset::built_ins().iter().chain(user_presets).find(|p| p.id == sound.preset_id);
    if let Some(preset) = preset
        && sound.mode == EQMode::Graphic
        && preset.bands.is_none()
        && sound.gains != preset.gains_array()
    {
        sound.gains = preset.gains_array();
        sound.preamp = preset.preamp;
    }
}

fn json<T: for<'de> Deserialize<'de>>(defaults: &Defaults, key: &str) -> Option<T> {
    match defaults.get(key) {
        Some(Value::Json(data)) => serde_json::from_slice(data).ok(),
        _ => None,
    }
}

/// Muting used to be a mode of its own that remembered the previous one; the volume was in dB.
#[derive(Deserialize)]
struct OldRule {
    #[serde(rename = "bundleID")]
    bundle_id: String,
    name: String,
    mode: OldMode,
    #[serde(rename = "presetID")]
    preset_id: String,
    volume: f32,
    #[serde(rename = "modeBeforeMute")]
    mode_before_mute: Option<OldMode>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum OldMode {
    Preset,
    Bypass,
    Mute,
}

impl From<OldRule> for AppRule {
    fn from(old: OldRule) -> Self {
        let muted = old.mode == OldMode::Mute;
        let mode = match if muted { old.mode_before_mute } else { Some(old.mode) } {
            Some(OldMode::Preset) => AppMode::Preset,
            Some(OldMode::Bypass) => AppMode::Original,
            Some(OldMode::Mute) | None => AppMode::Main,
        };
        // The volume only ever applied to apps with their own preset.
        let volume = if mode == AppMode::Preset { 10f32.powf(old.volume / 20.0).min(MAX_APP_VOLUME) } else { 1.0 };
        Self { app_id: old.bundle_id, name: old.name, muted, volume, mode, preset_id: old.preset_id }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::app_rule::AppRoute;

    fn defaults(entries: Vec<(&str, Value)>) -> Defaults {
        entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    fn data(json: &str) -> Value {
        Value::Json(json.as_bytes().to_vec())
    }

    #[test]
    fn everything_from_the_swift_version_is_kept() {
        let old = defaults(vec![
            ("hasOnboarded", Value::Flag(true)),
            ("isOn", Value::Flag(false)),
            ("autoPreset", Value::Flag(true)),
            ("showInDock", Value::Flag(true)),
            ("preferredDeviceUID", Value::Text("BuiltInSpeakerDevice".into())),
            ("language", Value::Text("en".into())),
            ("settings.BuiltInSpeakerDevice", data(r#"{"presetID":"rock","mode":"graphic","gains":[5,4,3,1,-1,-1,1,3,4,5],"bands":[],"preamp":-3,"bass":2.5,"clarity":1,"width":1.2,"loudness":0.3,"boost":2}"#)),
            ("settings.global", data(r#"{"presetID":"flat"}"#)),
            ("userPresets", data(r#"[{"id":"user.1","name":"Của tôi","icon":"star","gains":[1,0,0,0,0,0,0,0,0,0],"preamp":-1}]"#)),
            ("appRules", data(r#"[
                {"bundleID":"com.obsproject.obs-studio","name":"OBS Studio","mode":"mute","presetID":"flat","volume":0},
                {"bundleID":"us.zoom.xos","name":"Zoom","mode":"mute","presetID":"flat","volume":0,"modeBeforeMute":"bypass"},
                {"bundleID":"com.spotify.client","name":"Spotify","mode":"preset","presetID":"edm","volume":-6.0206}]"#)),
        ]);
        let config = convert(&old).unwrap();
        assert!(!config.is_on && config.auto_preset && config.show_in_dock && config.per_device_profiles);
        assert_eq!(config.preferred_device_id.as_deref(), Some("BuiltInSpeakerDevice"));
        assert_eq!(config.language, "en");
        assert_eq!(config.user_presets[0].name, "Của tôi");

        let sound = &config.sound["BuiltInSpeakerDevice"];
        assert_eq!((sound.preset_id.as_str(), sound.gains[0], sound.preamp), ("rock", 5.0, -3.0));
        assert_eq!((sound.bass, sound.width, sound.boost), (2.5, 1.2, 2.0));
        assert!(config.sound.contains_key("global"));

        let [obs, zoom, spotify] = &config.app_rules[..] else { panic!("three rules") };
        assert_eq!((obs.route(), obs.mode), (AppRoute::Muted, AppMode::Main));
        assert_eq!((zoom.route(), zoom.mode), (AppRoute::Muted, AppMode::Original));
        assert_eq!((spotify.route(), spotify.preset_id.as_str()), (AppRoute::Own, "edm"));
        assert!((spotify.volume - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_curve_saved_on_its_way_to_a_preset_arrives() {
        let old = defaults(vec![
            ("hasOnboarded", Value::Flag(true)),
            ("settings.speaker", data(r#"{"presetID":"pop","mode":"graphic","gains":[-3.7,-1.7,0.3,2.2,2.9,2.7,1.7,0.9,0.1,-1.6],"preamp":-1.4,"bass":2}"#)),
            ("settings.headphones", data(r#"{"presetID":"custom","mode":"graphic","gains":[-3.5,0,0,0,0,0,0,0,0,0],"preamp":-1}"#)),
            ("settings.tv", data(r#"{"presetID":"pop","mode":"graphic","gains":[-1,1,3,4,2,0,-1,0,1,2],"preamp":-6}"#)),
        ]);
        let sound = convert(&old).unwrap().sound;
        let pop = Preset::built_ins().iter().find(|p| p.id == "pop").unwrap();
        assert_eq!((sound["speaker"].gains, sound["speaker"].preamp), (pop.gains_array(), pop.preamp));
        assert_eq!(sound["speaker"].bass, 2.0, "effects are kept");
        assert_eq!((sound["headphones"].gains[0], sound["headphones"].preamp), (-3.5, -1.0), "a curve made by hand stays");
        assert_eq!(sound["tv"].preamp, -6.0, "the input level may differ from the preset's");
    }

    #[test]
    fn nothing_to_import_before_the_first_setup() {
        assert!(convert(&defaults(vec![])).is_none());
        assert!(convert(&defaults(vec![("hasOnboarded", Value::Flag(false))])).is_none());
    }
}
