use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::audio::engine::LatencyMode;
use crate::model::app_rule::AppRule;
use crate::model::preset::Preset;
use crate::model::sound::{SoundSettings, BAND_COUNT};

pub const GLOBAL_SOUND_KEY: &str = "global";

fn default_true() -> bool {
    true
}

fn default_language() -> String {
    "system".to_string()
}

fn default_theme_style() -> String {
    "auto".to_string()
}

fn default_mini_art_style() -> String {
    "vinyl".to_string()
}

fn default_mini_visualizer_style() -> String {
    "bars".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_true")]
    pub is_on: bool,
    #[serde(default)]
    pub has_onboarded: bool,
    #[serde(default)]
    pub preferred_device_id: Option<String>,
    #[serde(default = "default_true")]
    pub per_device_profiles: bool,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub virtual_device_id: Option<String>,
    #[serde(default)]
    pub last_real_default_id: Option<String>,
    #[serde(default)]
    pub latency: LatencyMode,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub auto_preset: bool,
    #[serde(default)]
    pub tray_hint_shown: bool,
    #[serde(default = "default_true")]
    pub dynamic_background: bool,
    #[serde(default = "default_true")]
    pub auto_mini_player: bool,
    #[serde(default = "default_theme_style")]
    pub theme_style: String,
    #[serde(default = "default_mini_art_style")]
    pub mini_art_style: String,
    #[serde(default = "default_mini_visualizer_style")]
    pub mini_visualizer_style: String,
    #[serde(default)]
    pub mini_portrait: bool,
    #[serde(default)]
    pub mini_pos_x: Option<i32>,
    #[serde(default)]
    pub mini_pos_y: Option<i32>,
    #[serde(default)]
    pub user_presets: Vec<Preset>,
    #[serde(default)]
    pub app_rules: Vec<AppRule>,
    #[serde(default)]
    pub sound: HashMap<String, SoundSettings>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            is_on: true,
            has_onboarded: false,
            preferred_device_id: None,
            per_device_profiles: true,
            language: default_language(),
            virtual_device_id: None,
            last_real_default_id: None,
            latency: LatencyMode::Balanced,
            close_to_tray: true,
            auto_preset: false,
            tray_hint_shown: false,
            dynamic_background: true,
            auto_mini_player: true,
            theme_style: default_theme_style(),
            mini_art_style: default_mini_art_style(),
            mini_visualizer_style: default_mini_visualizer_style(),
            mini_portrait: false,
            mini_pos_x: None,
            mini_pos_y: None,
            user_presets: Vec::new(),
            app_rules: Vec::new(),
            sound: HashMap::new(),
        }
    }
}

fn folder_lock() -> &'static Mutex<PathBuf> {
    static FOLDER: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Mutex::new(base.join("NavTune"))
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

    pub fn load() -> AppConfig {
        let path = Self::settings_path();
        if !path.exists() {
            return AppConfig::default();
        }
        match fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<AppConfig>(&text).ok())
        {
            Some(mut cfg) => {
                cfg.user_presets.retain(|p| p.gains.len() == BAND_COUNT);
                cfg.app_rules.retain(|r| !r.app_id.is_empty());
                cfg
            }
            None => {
                let broken = path.with_extension("json.broken");
                let _ = fs::copy(&path, broken);
                AppConfig::default()
            }
        }
    }

    pub fn save(config: &AppConfig) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(config)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Self::write_atomically(&Self::settings_path(), &json)
    }

    pub fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut temp = path.as_os_str().to_os_string();
        temp.push(".tmp");
        let temp_path = PathBuf::from(temp);
        fs::write(&temp_path, text)?;
        // Windows fs::rename overwrites via MoveFileExW(MOVEFILE_REPLACE_EXISTING) in std
        if let Err(_) = fs::rename(&temp_path, path) {
            let _ = fs::remove_file(path);
            fs::rename(&temp_path, path)?;
        }
        Ok(())
    }
}
