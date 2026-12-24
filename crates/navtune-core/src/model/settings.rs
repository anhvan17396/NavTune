use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::audio::engine::LatencyMode;
use crate::model::app_rule::{AppRule, MAX_APP_VOLUME};
use crate::model::legacy;
use crate::model::preset::Preset;
use crate::model::sound::{BAND_COUNT, SoundSettings};

/// Key of the sound used when devices don't have their own.
pub const GLOBAL_SOUND_KEY: &str = "global";

/// Everything NavTune remembers. The names in the file match the Windows version where both have the setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub is_on: bool,
    pub has_onboarded: bool,
    /// UID of the output device to use; `None` follows macOS.
    pub preferred_device_id: Option<String>,
    pub per_device_profiles: bool,
    /// "system", "vi" or "en".
    pub language: String,
    pub latency: LatencyMode,
    pub show_in_dock: bool,
    pub auto_preset: bool,
    pub dynamic_background: bool,
    pub auto_mini_player: bool,
    pub theme_style: String,
    pub mini_art_style: String,
    pub mini_visualizer_style: String,
    pub mini_portrait: bool,
    pub mini_pos_x: Option<i32>,
    pub mini_pos_y: Option<i32>,
    pub user_presets: Vec<Preset>,
    pub app_rules: Vec<AppRule>,
    /// By device UID, or `GLOBAL_SOUND_KEY`.
    pub sound: HashMap<String, SoundSettings>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            is_on: true,
            has_onboarded: false,
            preferred_device_id: None,
            per_device_profiles: true,
            language: "system".into(),
            latency: LatencyMode::default(),
            show_in_dock: false,
            auto_preset: false,
            dynamic_background: true,
            auto_mini_player: true,
            theme_style: "auto".into(),
            mini_art_style: "vinyl".into(),
            mini_visualizer_style: "bars".into(),
            mini_portrait: false,
            mini_pos_x: None,
            mini_pos_y: None,
            user_presets: Vec::new(),
            app_rules: Vec::new(),
            sound: HashMap::new(),
        }
    }
}

impl AppConfig {
    /// Drops entries that would misbehave, e.g. from a file edited by hand.
    fn sanitized(mut self) -> Self {
        self.user_presets.retain(|p| p.gains.len() == BAND_COUNT);
        self.app_rules.retain(|r| !r.app_id.is_empty() && !r.is_neutral());
        for rule in &mut self.app_rules {
            rule.volume = rule.volume.clamp(0.0, MAX_APP_VOLUME);
        }
        self
    }
}

/// Where the loaded settings came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsOrigin {
    File,
    /// First run after NavTune 1.3 or older; its settings were copied and are still there.
    Imported,
    /// The file couldn't be read; a copy was kept next to it.
    Broken,
    Fresh,
}

fn folder_lock() -> &'static Mutex<PathBuf> {
    static FOLDER: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        Mutex::new(home.join("Library/Application Support/NavTune"))
    })
}

pub struct SettingsStore;

impl SettingsStore {
    pub fn folder() -> PathBuf {
        folder_lock().lock().unwrap().clone()
    }

    pub fn set_folder(path: impl Into<PathBuf>) {
        *folder_lock().lock().unwrap() = path.into();
    }

    pub fn settings_path() -> PathBuf {
        Self::folder().join("settings.json")
    }

    pub fn load() -> (AppConfig, SettingsOrigin) {
        let path = Self::settings_path();
        match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<AppConfig>(&text) {
                Ok(config) => (config.sanitized(), SettingsOrigin::File),
                Err(_) => {
                    let _ = fs::copy(&path, path.with_extension("json.broken"));
                    (AppConfig::default(), SettingsOrigin::Broken)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => match legacy::import() {
                Some(config) => (config.sanitized(), SettingsOrigin::Imported),
                None => (AppConfig::default(), SettingsOrigin::Fresh),
            },
            Err(_) => (AppConfig::default(), SettingsOrigin::Broken),
        }
    }

    pub fn save(config: &AppConfig) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(config)?;
        Self::write_atomically(&Self::settings_path(), &json)
    }

    fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, text)?;
        fs::rename(&temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_the_windows_version_still_load() {
        let json = r#"{"isOn":true,"hasOnboarded":true,"virtualDeviceId":"x","latency":"safe","closeToTray":false,
            "appRules":[{"appId":"com.spotify.client","name":"Spotify","muted":true,"volume":1.0},{"appId":""}]}"#;
        let config = serde_json::from_str::<AppConfig>(json).unwrap().sanitized();
        assert_eq!(config.latency, LatencyMode::Safe);
        assert_eq!(config.app_rules.len(), 1);
        assert!(config.auto_mini_player, "settings missing from the file keep their defaults");
        let round_trip: AppConfig = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(round_trip, config);
    }

    #[test]
    fn a_broken_file_is_kept_aside() {
        let folder = std::env::temp_dir().join(format!("navtune-test-{}", uuid::Uuid::new_v4()));
        SettingsStore::set_folder(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(SettingsStore::settings_path(), "{ not json").unwrap();
        assert_eq!(SettingsStore::load(), (AppConfig::default(), SettingsOrigin::Broken));
        assert_eq!(fs::read_to_string(folder.join("settings.json.broken")).unwrap(), "{ not json");

        let mut config = AppConfig::default();
        config.theme_style = "dark".into();
        SettingsStore::save(&config).unwrap();
        assert_eq!(SettingsStore::load(), (config, SettingsOrigin::File));
        fs::remove_dir_all(&folder).unwrap();
    }
}
