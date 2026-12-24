//! How NavTune treats one app's audio instead of giving it the main sound.

use serde::{Deserialize, Serialize};

/// The loudest an app can be set to: 200%, which is +6 dB, protected by the limiter.
pub const MAX_APP_VOLUME: f32 = 2.0;

/// Which sound the app gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppMode {
    /// The same sound as everything else.
    #[default]
    Main,
    /// A preset of its own.
    Preset,
    /// Exactly as the app plays it.
    Original,
}

fn full_volume() -> f32 {
    1.0
}

fn flat_preset() -> String {
    "flat".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRule {
    /// Bundle identifier.
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub name: String,
    /// Nothing the app plays reaches the speakers or headphones. The app itself keeps running,
    /// so OBS still streams it and screen recorders still capture it.
    #[serde(default)]
    pub muted: bool,
    /// 1 = as loud as the app plays, up to `MAX_APP_VOLUME`.
    #[serde(default = "full_volume")]
    pub volume: f32,
    #[serde(default)]
    pub mode: AppMode,
    /// Used when `mode` is `Preset`; kept otherwise, so switching back remembers it.
    #[serde(default = "flat_preset")]
    pub preset_id: String,
}

/// How an app's audio travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRoute {
    /// Through the main chain with everything else.
    Main,
    /// Through a chain of its own.
    Own,
    /// Straight to the output, unprocessed.
    Untouched,
    /// Nowhere.
    Muted,
}

impl AppRule {
    pub fn new(app_id: &str, name: &str) -> Self {
        Self {
            app_id: app_id.to_string(),
            name: name.to_string(),
            muted: false,
            volume: 1.0,
            mode: AppMode::Main,
            preset_id: flat_preset(),
        }
    }

    pub fn has_full_volume(&self) -> bool {
        (self.volume - 1.0).abs() < 0.005
    }

    pub fn route(&self) -> AppRoute {
        if self.muted || self.volume < 0.005 {
            AppRoute::Muted
        } else if self.mode == AppMode::Preset || !self.has_full_volume() {
            AppRoute::Own
        } else if self.mode == AppMode::Original {
            AppRoute::Untouched
        } else {
            AppRoute::Main
        }
    }

    /// True when the rule changes nothing, so it needn't be kept.
    pub fn is_neutral(&self) -> bool {
        self.route() == AppRoute::Main
    }

    pub fn volume_db(&self) -> f32 {
        20.0 * self.volume.max(1e-4).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmuting_restores_how_the_app_was_handled() {
        let mut rule = AppRule::new("com.spotify.client", "Spotify");
        rule.mode = AppMode::Preset;
        rule.preset_id = "edm".into();
        rule.volume = 0.7;
        let before = rule.clone();
        rule.muted = true;
        assert_eq!(rule.route(), AppRoute::Muted);
        rule.muted = false;
        assert_eq!(rule, before);
        assert_eq!(rule.route(), AppRoute::Own);
    }

    #[test]
    fn rules_from_the_windows_version_still_decode() {
        let json = r#"{"appId":"com.spotify.client","name":"Spotify","muted":false,"volume":0.5}"#;
        let rule: AppRule = serde_json::from_str(json).unwrap();
        assert_eq!(rule.mode, AppMode::Main);
        assert_eq!(rule.route(), AppRoute::Own);
        let round_trip: AppRule = serde_json::from_str(&serde_json::to_string(&rule).unwrap()).unwrap();
        assert_eq!(round_trip, rule);
    }

    #[test]
    fn neutral_rules_are_not_kept() {
        let mut rule = AppRule::new("a", "A");
        assert!(rule.is_neutral());
        rule.preset_id = "rock".into();
        assert!(rule.is_neutral());
        rule.mode = AppMode::Original;
        assert!(!rule.is_neutral());
    }
}
