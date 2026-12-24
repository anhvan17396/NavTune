//! What NavTune is doing and remembers: devices, the engine, per-app rules, the current track and the settings.
//! Lives on the main thread. Nothing here draws or opens windows.

mod preview;
mod sound;
mod visuals;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use navtune_core::audio::hal::{GLOBAL, SYSTEM};
use navtune_core::audio::{
    AudioDevice, AudioEngine, AutoPresetPolicy, ContentDetector, ContentKind, ContentResult, EngineEvent,
    EngineState, LatencyMode, MediaCommand, MediaEvent, MediaInfo, MediaWatcher, PropertyListener, RouteProblem,
    SPECTRUM_BAND_COUNT, SpectrumModel, devices, processes,
};
use navtune_core::model::app_rule::{AppMode, AppRoute, MAX_APP_VOLUME};
use navtune_core::model::settings::{GLOBAL_SOUND_KEY, SettingsOrigin};
use navtune_core::model::{AppConfig, AppLanguage, AppRule, L10n, Preset, SettingsStore, SoundSettings, tr};
use objc2_core_audio::{
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices, kAudioHardwarePropertyProcessObjectList,
};
use uuid::Uuid;

use crate::log;
use crate::ui::theme::{Color, ThemeStyle};
pub use sound::{Effect, Range};
use sound::PresetTransition;
pub use visuals::{Needle, Visuals};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const SAVE_DELAY: Duration = Duration::from_millis(500);
/// Connecting headphones changes the device list and the default device in several steps.
const DEVICE_DELAY: Duration = Duration::from_millis(150);
/// Catches the rest of a burst of new audio processes.
const PROCESS_DELAY: Duration = Duration::from_millis(150);
const RULE_DELAY: Duration = Duration::from_millis(150);
/// Audio devices need a moment after the Mac wakes.
const WAKE_DELAY: Duration = Duration::from_millis(1500);
const RUNNING_POLL: Duration = Duration::from_millis(500);
const STANDBY_POLL: Duration = Duration::from_secs(2);
const MAX_RECOVERIES: u32 = 3;
/// Problems further apart than this count as unrelated.
const RECOVERY_MEMORY: Duration = Duration::from_secs(30);
/// How long the mini player stays after the music pauses.
const MINI_LINGER: Duration = Duration::from_secs(14);
/// How long the now-playing helper keeps running when nobody needs it.
const MEDIA_LINGER: Duration = Duration::from_secs(30);

/// Messages from other threads and from system notifications, handled on the main thread.
pub enum AppMsg {
    DevicesChanged,
    ProcessesChanged,
    ActivityChanged,
    ContentDetected(u64, ContentResult),
    Media(MediaEvent),
}

#[derive(Clone)]
pub struct WakeChannel {
    queue: Arc<Mutex<VecDeque<AppMsg>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl WakeChannel {
    /// `wake` must arrange for `AppState::process_messages` to run on the main thread soon.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { queue: Arc::default(), wake: Arc::new(wake) }
    }

    fn send(&self, message: AppMsg) {
        let mut queue = self.queue.lock().unwrap();
        let was_empty = queue.is_empty();
        queue.push_back(message);
        drop(queue);
        if was_empty {
            (self.wake)();
        }
    }

    fn drain(&self) -> VecDeque<AppMsg> {
        std::mem::take(&mut *self.queue.lock().unwrap())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineIssue {
    NoOutputDevice,
    StartFailed(String),
    ConnectionLost,
    /// Apps play but only silence arrives; most likely the permission is missing.
    NoSignal,
}

/// One row on the Apps page.
#[derive(Debug, Clone, PartialEq)]
pub struct AppEntry {
    pub app_id: String,
    pub name: String,
    pub path: Option<String>,
    pub is_playing: bool,
    pub is_running: bool,
    /// Neutral if the user hasn't changed anything.
    pub rule: AppRule,
}

impl AppEntry {
    pub fn is_muted(&self) -> bool {
        self.rule.route() == AppRoute::Muted
    }
}

/// Why the mini player has no live video to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoIssue {
    NoPermission,
    NoWindow,
    /// The playing window is minimized or on another desktop.
    Hidden,
    Failed,
}

/// When to do work that waits.
#[derive(Default)]
struct Deadlines {
    save: Option<Instant>,
    devices: Option<Instant>,
    processes: Option<Instant>,
    rules: Option<Instant>,
    restart: Option<Instant>,
    wake: Option<Instant>,
    poll: Option<Instant>,
    media_stop: Option<Instant>,
}

pub struct AppState {
    /// Made-up data for screenshots; touches neither audio nor files.
    pub preview: bool,
    wake: WakeChannel,
    pub config: AppConfig,
    engine: AudioEngine,
    spectrum: SpectrumModel,
    detector: ContentDetector,
    listeners: Vec<PropertyListener>,

    media_watcher: Option<MediaWatcher>,
    media_unavailable: bool,
    pub media: Option<MediaInfo>,
    /// Counts up when the cover may have changed.
    pub media_revision: u64,
    media_paused_since: Option<Instant>,
    /// The user closed the mini player; don't bring it back during this song.
    pub mini_dismissed: bool,
    /// Requests for the window layer, which clears them.
    pub open_mini_requested: bool,
    pub close_mini_requested: bool,
    pub visuals: Visuals,
    /// The mini player shows the live video instead of the cover.
    pub mini_video_mode: bool,
    pub mini_video_crop: bool,
    pub mini_video_issue: Option<VideoIssue>,
    /// The part of the captured window to show, from 0 to 1.
    pub mini_video_area: [f32; 4],

    /// The sound of the active device. During a transition its gains are on their way to the new preset's.
    pub sound: SoundSettings,
    transition: Option<PresetTransition>,
    pub bypass: bool,
    pub issue: Option<EngineIssue>,
    pub active_device: Option<AudioDevice>,
    pub devices: Vec<AudioDevice>,
    pub apps: Vec<AppEntry>,

    /// Kept up to date by the window layer, because asking macOS takes a while.
    pub launches_at_login: bool,
    pub welcome_requested: bool,
    pub preset_message: Option<String>,
    pub selected_band_id: Option<Uuid>,
    pub detected_content: Option<ContentKind>,
    detector_generation: u64,
    auto_policy: AutoPresetPolicy,

    recovery_attempts: u32,
    last_recovery: Option<Instant>,
    windows_visible: bool,
    due: Deadlines,
    /// The interface or the menu bar shows something outdated.
    pub needs_redraw: bool,
    pub needs_menu_update: bool,
}

impl AppState {
    pub fn new(wake: WakeChannel, preview: bool) -> Self {
        let (config, origin) =
            if preview { (AppConfig::default(), SettingsOrigin::Fresh) } else { SettingsStore::load() };
        L10n::apply(AppLanguage::parse(&config.language));

        let on_activity = wake.clone();
        let mut state = Self {
            preview,
            engine: AudioEngine::new(move || on_activity.send(AppMsg::ActivityChanged)),
            spectrum: SpectrumModel::new(),
            detector: ContentDetector::new(),
            listeners: Vec::new(),
            media_watcher: None,
            media_unavailable: false,
            media: None,
            media_revision: 0,
            media_paused_since: None,
            mini_dismissed: false,
            open_mini_requested: false,
            close_mini_requested: false,
            visuals: Visuals::default(),
            mini_video_mode: config.mini_art_style == "video",
            mini_video_crop: true,
            mini_video_issue: None,
            mini_video_area: [0.0, 0.0, 1.0, 1.0],
            sound: SoundSettings::default(),
            transition: None,
            bypass: false,
            issue: None,
            active_device: None,
            devices: Vec::new(),
            apps: Vec::new(),
            launches_at_login: false,
            welcome_requested: false,
            preset_message: None,
            selected_band_id: None,
            detected_content: None,
            detector_generation: 0,
            auto_policy: AutoPresetPolicy::new(),
            recovery_attempts: 0,
            last_recovery: None,
            windows_visible: false,
            due: Deadlines::default(),
            needs_redraw: true,
            needs_menu_update: true,
            config,
            wake,
        };
        if preview {
            state.fill_with_samples();
            state.load_sound();
            return state;
        }

        match origin {
            SettingsOrigin::Imported => {
                log::info("Settings imported from an earlier version of NavTune");
                state.schedule_save();
            }
            SettingsOrigin::Broken => log::error("The settings file was unreadable; a copy was kept"),
            SettingsOrigin::File | SettingsOrigin::Fresh => {}
        }
        let (detected, message) = (state.wake.clone(), |text: String| log::info(text));
        state.detector.set_callbacks(
            Arc::new(move |generation, result| detected.send(AppMsg::ContentDetected(generation, result))),
            Arc::new(message),
        );
        state.observe_audio_system();
        state.devices = devices::output_devices();
        state.active_device = state.resolve_active_device();
        state.load_sound();
        state.engine.refresh_processes();
        state.restart_engine(false);
        state.refresh_apps();
        state
    }

    fn observe_audio_system(&mut self) {
        for (property, message) in [
            (kAudioHardwarePropertyDevices, (|| AppMsg::DevicesChanged) as fn() -> AppMsg),
            (kAudioHardwarePropertyDefaultOutputDevice, || AppMsg::DevicesChanged),
            (kAudioHardwarePropertyProcessObjectList, || AppMsg::ProcessesChanged),
        ] {
            let wake = self.wake.clone();
            match PropertyListener::new(SYSTEM, property, GLOBAL, move || wake.send(message())) {
                Some(listener) => self.listeners.push(listener),
                None => log::error(format!("Can't observe audio property {property:#x}")),
            }
        }
    }

    // MARK: - Status

    pub fn is_on(&self) -> bool {
        self.config.is_on && self.config.has_onboarded
    }

    pub fn is_welcome_visible(&self) -> bool {
        !self.config.has_onboarded || self.welcome_requested
    }

    fn engine_state(&self) -> EngineState {
        match (self.preview, self.is_on()) {
            (true, true) => EngineState::Running,
            (true, false) => EngineState::Off,
            _ => self.engine.state(),
        }
    }

    fn is_processing(&self) -> bool {
        self.engine.state() == EngineState::Running
    }

    pub fn status_text(&self) -> &'static str {
        if !self.is_on() {
            tr("Đang tắt", "Off")
        } else if self.issue.is_some() {
            tr("Có lỗi", "Error")
        } else if self.bypass {
            tr("Bản gốc", "Original")
        } else {
            match self.engine_state() {
                EngineState::Standby => tr("Chờ âm thanh", "Standby"),
                EngineState::Running => tr("Đang hoạt động", "Active"),
                EngineState::Off => tr("Đang khởi động", "Starting"),
            }
        }
    }

    pub fn status_color(&self) -> Color {
        const GRAY: Color = Color::rgb(138, 138, 150);
        if !self.is_on() {
            GRAY
        } else if self.issue.is_some() {
            Color::rgb(240, 140, 30)
        } else if self.bypass {
            Color::rgb(48, 138, 248)
        } else {
            match self.engine_state() {
                EngineState::Standby => Color::rgb(20, 184, 166),
                EngineState::Running => Color::BRAND_GREEN,
                EngineState::Off => GRAY,
            }
        }
    }

    pub fn issue_text(&self) -> Option<String> {
        let device = self.active_device_name();
        Some(match self.issue.as_ref()? {
            EngineIssue::NoOutputDevice => tr(
                "Không tìm thấy loa hoặc tai nghe nào để phát âm thanh.",
                "No speakers or headphones found to play sound.",
            )
            .to_string(),
            EngineIssue::StartFailed(detail) if L10n::is_vietnamese() => {
                format!("{detail}. Thiết bị “{device}” có thể chưa sẵn sàng hoặc không được hỗ trợ.")
            }
            EngineIssue::StartFailed(detail) => format!("{detail}. “{device}” may not be ready or supported."),
            EngineIssue::ConnectionLost if L10n::is_vietnamese() => {
                format!("Mất kết nối với “{device}”. Bấm “Thử lại”, hoặc chọn thiết bị khác ở trang Thiết bị.")
            }
            EngineIssue::ConnectionLost => {
                format!("Lost connection to “{device}”. Click “Try again” or pick another device on the Devices page.")
            }
            EngineIssue::NoSignal => tr(
                "Ứng dụng đang phát nhưng NavTune không nhận được âm thanh. Hãy bật quyền “Ghi âm thanh hệ thống” cho NavTune, rồi bấm “Thử lại”.",
                "Apps are playing but NavTune receives no audio. Allow “System Audio Recording” for NavTune, then click “Try again”.",
            )
            .to_string(),
        })
    }

    fn set_issue(&mut self, issue: Option<EngineIssue>) {
        if self.issue == issue {
            return;
        }
        if let Some(issue) = &issue {
            log::error(format!("Problem: {issue:?} on {}", self.active_device_name()));
        }
        self.issue = issue;
        self.mark_changed();
    }

    pub fn active_device_name(&self) -> &str {
        self.active_device.as_ref().map_or_else(|| tr("Không có thiết bị", "No device"), |d| d.name.as_str())
    }

    pub fn sample_rate(&self) -> f64 {
        self.engine.sample_rate()
    }

    pub fn sample_rate_text(&self) -> String {
        if self.engine_state() == EngineState::Off {
            "—".into()
        } else {
            format!("{:.1} kHz", self.sample_rate() / 1000.0)
        }
    }

    pub fn latency_text(&self) -> String {
        match self.engine.latency_ms() {
            Some(ms) => format!("≈ {ms:.0} ms"),
            None if self.preview => "≈ 21 ms".into(),
            None => "—".into(),
        }
    }

    pub fn output_level(&self) -> f32 {
        match self.is_processing() {
            true => self.engine.loudest().current_output_level(),
            false if self.preview => 0.62,
            false => 0.0,
        }
    }

    pub fn gain_reduction_db(&self) -> f32 {
        if self.is_processing() { self.engine.loudest().current_gain_reduction_db() } else { 0.0 }
    }

    /// The last samples played, for the oscilloscope. Returns false when nothing is processed.
    pub fn recent_waveform(&self, samples: &mut [f32]) -> bool {
        if self.preview {
            preview::sample_waveform(samples);
        } else if self.is_processing() {
            self.engine.loudest().copy_recent_samples(samples);
        }
        self.preview || self.is_processing()
    }

    /// Bars and their slowly falling peaks, from 0 to 1. `None` when nothing is processed.
    pub fn spectrum_bands(&mut self) -> Option<(&[f32; SPECTRUM_BAND_COUNT], &[f32; SPECTRUM_BAND_COUNT])> {
        if self.preview {
            return Some(preview::sample_bands());
        }
        if !self.is_processing() {
            return None;
        }
        let source = self.engine.loudest().clone();
        Some(self.spectrum.update(Instant::now(), Some(&source), self.engine.sample_rate()))
    }

    pub fn has_saved_sound(&self, device_id: &str) -> bool {
        self.config.sound.contains_key(device_id)
    }

    fn mark_changed(&mut self) {
        self.needs_redraw = true;
        self.needs_menu_update = true;
    }

    // MARK: - Settings

    pub fn set_is_on(&mut self, on: bool) {
        if on && !self.config.has_onboarded {
            return self.complete_onboarding();
        }
        if self.config.is_on == on {
            return;
        }
        self.config.is_on = on;
        if !on {
            self.set_bypass(false);
        }
        self.settings_changed();
        self.restart_engine(false);
    }

    /// Lets the original sound through for comparison.
    pub fn set_bypass(&mut self, bypass: bool) {
        if self.bypass == bypass {
            return;
        }
        self.bypass = bypass;
        self.push_sound();
        self.detector.set_paused(bypass);
        self.mark_changed();
    }

    pub fn complete_onboarding(&mut self) {
        self.welcome_requested = false;
        if !self.is_on() {
            self.config.has_onboarded = true;
            self.config.is_on = true;
            self.restart_engine(false);
        }
        self.settings_changed();
    }

    pub fn set_auto_preset(&mut self, on: bool) {
        if self.config.auto_preset == on {
            return;
        }
        self.config.auto_preset = on;
        self.detected_content = None;
        self.reset_detector(!on);
        self.settings_changed();
    }

    pub fn set_language(&mut self, language: AppLanguage) {
        self.config.language = language.code().to_string();
        L10n::apply(language);
        self.settings_changed();
    }

    pub fn set_show_in_dock(&mut self, show: bool) {
        self.config.show_in_dock = show;
        self.settings_changed();
    }

    pub fn set_dynamic_background(&mut self, on: bool) {
        self.config.dynamic_background = on;
        self.settings_changed();
    }

    pub fn set_auto_mini_player(&mut self, on: bool) {
        self.config.auto_mini_player = on;
        self.mini_dismissed = false;
        if on && self.has_playing_media() {
            self.open_mini_requested = true;
        }
        self.settings_changed();
    }

    pub fn set_mini_position(&mut self, x: i32, y: i32) {
        if (self.config.mini_pos_x, self.config.mini_pos_y) != (Some(x), Some(y)) {
            (self.config.mini_pos_x, self.config.mini_pos_y) = (Some(x), Some(y));
            self.schedule_save();
        }
    }

    pub fn theme_style(&self) -> ThemeStyle {
        ThemeStyle::parse(&self.config.theme_style)
    }

    pub fn set_theme_style(&mut self, style: ThemeStyle) {
        self.config.theme_style = style.code().to_string();
        self.settings_changed();
    }

    pub fn set_mini_art_style(&mut self, style: &str) {
        self.config.mini_art_style = style.to_string();
        self.mini_video_mode = style == "video";
        self.settings_changed();
    }

    /// Switches between the live video and the cover for now, without changing the settings.
    pub fn toggle_mini_video(&mut self) {
        self.mini_video_mode = !self.mini_video_mode;
        self.needs_redraw = true;
    }

    pub fn set_mini_visualizer(&mut self, style: &str) {
        self.config.mini_visualizer_style = style.to_string();
        self.settings_changed();
    }

    pub fn set_mini_portrait(&mut self, portrait: bool) {
        self.config.mini_portrait = portrait;
        self.settings_changed();
    }

    pub fn set_per_device_profiles(&mut self, on: bool) {
        if self.config.per_device_profiles != on {
            self.config.per_device_profiles = on;
            self.load_sound();
            self.settings_changed();
        }
    }

    /// `None` follows macOS.
    pub fn set_preferred_device(&mut self, device_id: Option<String>) {
        if self.config.preferred_device_id != device_id {
            self.config.preferred_device_id = device_id;
            self.settings_changed();
            self.devices_changed();
        }
    }

    pub fn set_latency(&mut self, mode: LatencyMode) {
        if self.config.latency != mode {
            self.config.latency = mode;
            self.settings_changed();
            self.restart_engine(false);
        }
    }

    fn settings_changed(&mut self) {
        self.schedule_save();
        self.mark_changed();
    }

    /// Saves once dragging pauses instead of on every step.
    fn schedule_save(&mut self) {
        if !self.preview {
            self.due.save = Some(Instant::now() + SAVE_DELAY);
        }
    }

    fn save(&mut self) {
        self.due.save = None;
        if !self.preview
            && let Err(error) = SettingsStore::save(&self.config)
        {
            log::error(format!("Saving the settings failed: {error}"));
        }
    }

    // MARK: - Per-app rules

    pub fn set_app_muted(&mut self, app: &AppEntry, muted: bool) {
        self.change_rule(app, |rule| {
            rule.muted = muted;
            // Unmuting an app whose volume is at zero should make it audible.
            if !muted && rule.volume < 0.005 {
                rule.volume = 1.0;
            }
        });
        self.route_apps();
    }

    pub fn set_app_volume(&mut self, app: &AppEntry, volume: f32) {
        self.change_rule(app, |rule| rule.volume = volume.clamp(0.0, MAX_APP_VOLUME));
        // A chain that exists follows the slider at once; chains come and go only when it rests,
        // because each one takes a moment to set up.
        self.push_app_sounds();
        if !self.preview {
            self.due.rules = Some(Instant::now() + RULE_DELAY);
        }
    }

    /// The main sound, the original sound, or a preset of the app's own.
    pub fn set_app_sound(&mut self, app: &AppEntry, mode: AppMode, preset_id: Option<&str>) {
        self.change_rule(app, |rule| {
            rule.mode = mode;
            if let Some(id) = preset_id {
                rule.preset_id = id.to_string();
            }
        });
        self.route_apps();
    }

    fn change_rule(&mut self, app: &AppEntry, change: impl FnOnce(&mut AppRule)) {
        let rules = &mut self.config.app_rules;
        let index = rules.iter().position(|r| r.app_id == app.app_id);
        let mut rule = index.map_or_else(|| AppRule::new(&app.app_id, &app.name), |i| rules[i].clone());
        change(&mut rule);
        match index {
            Some(i) if rule.is_neutral() => {
                rules.remove(i);
            }
            Some(i) => rules[i] = rule.clone(),
            None if rule.is_neutral() => {}
            None => rules.push(rule.clone()),
        }
        if let Some(entry) = self.apps.iter_mut().find(|a| a.app_id == app.app_id) {
            entry.rule = rule;
        }
        self.settings_changed();
    }

    /// What an app with its own chain should sound like, and whether to skip processing altogether.
    fn app_sound(&self, rule: &AppRule) -> (SoundSettings, bool) {
        let mut sound = match rule.mode {
            _ if self.bypass => SoundSettings::default(),
            AppMode::Main => self.sound.clone(),
            AppMode::Original => SoundSettings::default(),
            AppMode::Preset => {
                let mut sound = SoundSettings::default();
                if let Some(preset) = self.find_preset(&rule.preset_id) {
                    sound.apply_preset(preset);
                }
                sound
            }
        };
        sound.boost += rule.volume_db();
        (sound, self.bypass && rule.has_full_volume())
    }

    fn app_sounds(&self) -> HashMap<String, (SoundSettings, bool)> {
        self.config
            .app_rules
            .iter()
            .filter(|r| r.route() == AppRoute::Own)
            .map(|r| (r.app_id.clone(), self.app_sound(r)))
            .collect()
    }

    fn push_app_sounds(&self) {
        let sounds = self.app_sounds();
        if !sounds.is_empty() {
            self.engine.update_sounds(&self.config.app_rules, |r| sounds.get(&r.app_id).cloned().unwrap_or_default());
        }
    }

    /// Sends every app where its rule says. Muting also works while the engine is stopped;
    /// turning NavTune off gives every app its sound back.
    fn route_apps(&mut self) {
        self.due.rules = None;
        if self.preview {
            return;
        }
        let sounds = self.app_sounds();
        let rules: &[AppRule] = if self.is_on() { &self.config.app_rules } else { &[] };
        let muted_before = self.engine.muted_count();
        let problems = self.engine.route(rules, |r| sounds.get(&r.app_id).cloned().unwrap_or_default());
        for problem in problems {
            match problem {
                RouteProblem::Mute(error) => log::error(format!("Muting failed: {error}")),
                RouteProblem::AppChain { app_id, error } => {
                    log::error(format!("{app_id} keeps its original sound: {error}"));
                }
                RouteProblem::MainRestarted(None) => log::info("Main chain restarted for a new route"),
                RouteProblem::MainRestarted(Some(error)) => {
                    log::error(format!("Restarting the main chain failed: {error}"));
                    self.due.restart = Some(Instant::now());
                }
            }
        }
        if self.engine.muted_count() != muted_before {
            log::info(format!("Muted audio processes: {}", self.engine.muted_count()));
        }
    }

    /// Apps that use audio, then apps with a rule that aren't running.
    fn refresh_apps(&mut self) {
        if self.preview {
            return;
        }
        let rules = &self.config.app_rules;
        let mut entries: Vec<AppEntry> = self
            .engine
            .apps()
            .into_iter()
            .map(|app| AppEntry {
                rule: rules
                    .iter()
                    .find(|r| r.app_id == app.app_id)
                    .cloned()
                    .unwrap_or_else(|| AppRule::new(&app.app_id, &app.name)),
                app_id: app.app_id,
                name: app.name,
                path: app.path,
                is_playing: app.is_playing,
                is_running: true,
            })
            .collect();
        for rule in rules {
            if !entries.iter().any(|e| e.app_id == rule.app_id) {
                entries.push(AppEntry {
                    app_id: rule.app_id.clone(),
                    name: rule.name.clone(),
                    path: processes::app_path(&rule.app_id),
                    is_playing: false,
                    is_running: processes::is_app_running(&rule.app_id),
                    rule: rule.clone(),
                });
            }
        }
        if entries != self.apps {
            self.apps = entries;
            self.needs_redraw = true;
        }
    }

    /// For the quick mute buttons in the menu bar panel.
    pub fn quick_mute_apps(&self) -> impl Iterator<Item = &AppEntry> {
        self.apps.iter().filter(|a| a.is_playing || a.is_muted())
    }

    // MARK: - Now playing

    pub fn has_playing_media(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.is_playing)
    }

    /// The cover's file.
    pub fn cover(&self) -> Option<&[u8]> {
        self.media.as_ref()?.thumbnail.as_ref().map(|file| file.as_slice())
    }

    pub fn media_command(&mut self, command: MediaCommand) {
        if let Some(watcher) = &self.media_watcher {
            watcher.send(command);
        }
        // Shown at once; the player's answer follows a moment later.
        if command == MediaCommand::TogglePlayPause
            && let Some(media) = &mut self.media
        {
            media.is_playing = !media.is_playing;
        }
        self.needs_redraw = true;
    }

    fn media_changed(&mut self, info: Option<MediaInfo>) {
        let track = |m: &Option<MediaInfo>| {
            m.as_ref().map(|m| (m.source_id.clone(), m.title.clone(), m.artist.clone()))
        };
        let (was_playing, new_track) = (self.has_playing_media(), track(&self.media) != track(&info));
        let cover = |m: &Option<MediaInfo>| m.as_ref().and_then(|m| m.thumbnail.clone());
        if new_track || cover(&self.media) != cover(&info) {
            self.media_revision += 1;
        }
        self.media = info;
        self.needs_redraw = true;

        if self.has_playing_media() {
            self.media_paused_since = None;
            self.close_mini_requested = false;
            if self.config.auto_mini_player && !self.mini_dismissed && (!was_playing || new_track) {
                self.open_mini_requested = true;
            }
        } else {
            if self.media.is_none() {
                self.mini_dismissed = false;
            }
            self.media_paused_since.get_or_insert_with(Instant::now);
        }
    }

    /// Tell the state when windows open or close, so it only does work somebody can see.
    pub fn set_windows_visible(&mut self, visible: bool) {
        self.windows_visible = visible;
        self.update_media_watcher();
    }

    /// The helper that reads the current track only runs while a window shows it,
    /// or while something plays that the mini player should open for.
    fn update_media_watcher(&mut self) {
        let wanted = self.windows_visible || (self.config.auto_mini_player && self.engine.is_anything_playing());
        if self.preview || self.media_unavailable {
            return;
        }
        if wanted {
            self.due.media_stop = None;
            if self.media_watcher.is_none() {
                let wake = self.wake.clone();
                self.media_watcher =
                    Some(MediaWatcher::start(Arc::new(move |event| wake.send(AppMsg::Media(event)))));
            }
        } else if self.media_watcher.is_some() && self.due.media_stop.is_none() {
            self.due.media_stop = Some(Instant::now() + MEDIA_LINGER);
        }
    }

    // MARK: - Devices and the engine

    fn resolve_active_device(&self) -> Option<AudioDevice> {
        let preferred = self.config.preferred_device_id.as_deref();
        if let Some(device) = self.devices.iter().find(|d| Some(d.id.as_str()) == preferred) {
            return Some(device.clone());
        }
        let default = devices::default_output_device()?;
        self.devices.iter().find(|d| d.object == default).cloned().or_else(|| AudioDevice::from_object(default))
    }

    fn devices_changed(&mut self) {
        if self.preview {
            let id = self.config.preferred_device_id.clone();
            self.active_device = self.devices.iter().find(|d| Some(&d.id) == id.as_ref()).cloned();
            return;
        }
        self.due.devices = None;
        self.devices = devices::output_devices();
        let next = self.resolve_active_device();
        let before = std::mem::replace(&mut self.active_device, next);
        self.mark_changed();

        // The object is new when a device reconnects, even though it is the same device.
        let (old, new) = (before.as_ref(), self.active_device.as_ref());
        if old.map(|d| d.object) == new.map(|d| d.object) {
            return;
        }
        log::info(format!(
            "Output device: {} → {}",
            old.map_or("none", |d| d.name.as_str()),
            new.map_or("none", |d| d.name.as_str())
        ));
        if old.map(|d| &d.id) != new.map(|d| &d.id) {
            self.load_sound();
        }
        self.restart_engine(false);
    }

    /// Starts over with the current device and settings, or stops if NavTune is off.
    pub fn restart_engine(&mut self, is_recovery: bool) {
        if self.preview {
            return;
        }
        self.due.restart = None;
        if !is_recovery {
            self.recovery_attempts = 0;
        }
        self.engine.stop();
        self.spectrum.clear();
        self.set_issue(None);

        if self.is_on() {
            match self.active_device.clone() {
                None => self.set_issue(Some(EngineIssue::NoOutputDevice)),
                Some(device) => match self.engine.start(&device, self.config.latency, &self.config.app_rules) {
                    Ok(()) => log::info(format!("Started on {} at {:.0} Hz", device.name, self.sample_rate())),
                    Err(error) => {
                        self.set_issue(Some(EngineIssue::StartFailed(error.to_string())));
                        self.recover_later("could not start");
                    }
                },
            }
        }
        self.push_sound();
        self.route_apps();
        self.engine_state_changed();
    }

    fn engine_state_changed(&mut self) {
        self.reset_detector(false);
        self.due.poll = match self.engine.state() {
            EngineState::Off => None,
            EngineState::Running => Some(Instant::now() + RUNNING_POLL),
            EngineState::Standby => Some(Instant::now() + STANDBY_POLL),
        };
        self.mark_changed();
    }

    fn handle_engine_event(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::StateChanged => {
                log::info(if self.is_processing() { "Resumed" } else { "Standby: nothing is playing" });
                if self.issue == Some(EngineIssue::NoSignal) {
                    self.set_issue(None);
                }
                self.engine_state_changed();
            }
            EngineEvent::SignalChanged => {
                self.set_issue(self.engine.has_no_signal().then_some(EngineIssue::NoSignal));
            }
            EngineEvent::NeedsRestart(reason) => {
                if self.last_recovery.is_none_or(|t| t.elapsed() > RECOVERY_MEMORY) {
                    self.recovery_attempts = 0;
                }
                self.recover_later(&reason);
                if self.recovery_attempts > MAX_RECOVERIES {
                    self.engine.stop();
                    self.set_issue(Some(EngineIssue::ConnectionLost));
                    self.route_apps();
                    self.engine_state_changed();
                }
            }
        }
    }

    /// The first attempt is immediate, the next ones wait a little longer each time.
    fn recover_later(&mut self, reason: &str) {
        self.recovery_attempts += 1;
        self.last_recovery = Some(Instant::now());
        if self.recovery_attempts <= MAX_RECOVERIES {
            log::info(format!("Restarting the engine ({reason}), attempt {}", self.recovery_attempts));
            self.due.restart = Some(Instant::now() + Duration::from_secs(self.recovery_attempts as u64 - 1));
        }
    }

    /// Looks at once, so that a muted app's new audio process is silenced before it is heard, and again shortly after.
    pub fn processes_changed(&mut self) {
        if self.preview {
            return;
        }
        self.due.processes = Some(Instant::now() + PROCESS_DELAY);
        self.read_processes();
    }

    fn read_processes(&mut self) {
        if self.engine.refresh_processes() {
            self.route_apps();
            self.activity_changed();
        }
    }

    fn activity_changed(&mut self) {
        if let Some(event) = self.engine.activity_changed(Instant::now()) {
            self.handle_engine_event(event);
        }
        self.refresh_apps();
        self.update_media_watcher();
    }

    pub fn system_woke(&mut self) {
        self.due.wake = Some(Instant::now() + WAKE_DELAY);
    }

    // MARK: - Content detection

    fn reset_detector(&mut self, release_model: bool) {
        self.auto_policy.reset();
        if self.config.auto_preset && self.is_processing() {
            self.detector.set_paused(self.bypass);
            self.detector_generation = self.detector.start(self.engine.processor().clone());
        } else {
            self.detector.stop(release_model);
        }
    }

    fn content_detected(&mut self, generation: u64, result: &ContentResult) {
        if generation != self.detector_generation || !self.config.auto_preset || !self.is_processing() {
            return;
        }
        let Some(kind) = self.auto_policy.next(result) else { return };
        self.detected_content = Some(kind);
        self.needs_redraw = true;
        if self.sound.preset_id != kind.preset_id()
            && let Some(preset) = Preset::built_ins().iter().find(|p| p.id == kind.preset_id())
        {
            log::info(format!("Auto preset: {} ({})", preset.id, result.summary));
            self.glide_to_preset(preset);
        }
    }

    pub fn detected_content_text(&self) -> &'static str {
        self.detected_content.map_or_else(|| tr("Đang nghe…", "Listening…"), ContentKind::title)
    }

    // MARK: - Messages and time

    pub fn process_messages(&mut self) {
        for message in self.wake.drain() {
            match message {
                AppMsg::DevicesChanged => self.due.devices = Some(Instant::now() + DEVICE_DELAY),
                AppMsg::ProcessesChanged => self.processes_changed(),
                AppMsg::ActivityChanged => self.activity_changed(),
                AppMsg::ContentDetected(generation, result) => self.content_detected(generation, &result),
                AppMsg::Media(MediaEvent::Changed(info)) => self.media_changed(info),
                AppMsg::Media(MediaEvent::Unavailable(reason)) => {
                    log::error(format!("The current track can't be read: {reason}"));
                    self.media_unavailable = true;
                    self.media_watcher = None;
                }
            }
        }
    }

    /// Does everything that is due. Call at `next_deadline`.
    pub fn tick(&mut self, now: Instant) {
        fn is_due(deadline: &mut Option<Instant>, now: Instant) -> bool {
            deadline.take_if(|due| *due <= now).is_some()
        }
        if is_due(&mut self.due.processes, now) {
            self.read_processes();
        }
        if is_due(&mut self.due.rules, now) {
            self.route_apps();
        }
        if is_due(&mut self.due.devices, now) {
            self.devices_changed();
        }
        if is_due(&mut self.due.wake, now) {
            log::info("The Mac woke up");
            self.devices_changed();
            self.restart_engine(false);
        }
        if is_due(&mut self.due.restart, now) && self.is_on() {
            self.restart_engine(true);
        }
        if is_due(&mut self.due.poll, now) {
            self.due.poll = Some(now + if self.is_processing() { RUNNING_POLL } else { STANDBY_POLL });
            if let Some(event) = self.engine.poll(now) {
                self.handle_engine_event(event);
            }
        }
        if is_due(&mut self.due.media_stop, now) {
            self.media_watcher = None;
        }
        if is_due(&mut self.due.save, now) {
            self.save();
        }
        if self.mini_linger_end().is_some_and(|end| end <= now) {
            self.media_paused_since = None;
            self.mini_dismissed = false;
            self.close_mini_requested = true;
        }
        self.step_transition(now);
    }

    fn mini_linger_end(&self) -> Option<Instant> {
        self.media_paused_since.filter(|_| !self.has_playing_media()).map(|since| since + MINI_LINGER)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let due = &self.due;
        [
            due.save,
            due.devices,
            due.processes,
            due.rules,
            due.restart,
            due.wake,
            due.poll,
            due.media_stop,
            self.mini_linger_end(),
            self.transition.as_ref().map(PresetTransition::next_step),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Call once before quitting. Every app gets its sound back.
    pub fn shutdown(&mut self) {
        self.listeners.clear();
        self.media_watcher = None;
        self.detector.dispose();
        if self.due.save.is_some() {
            self.save();
        }
        self.engine.stop();
        self.engine.unmute_all();
        if !self.preview {
            log::info("Quit");
        }
    }

    fn sound_key(&self) -> String {
        match &self.active_device {
            Some(device) if self.config.per_device_profiles => device.id.clone(),
            _ => GLOBAL_SOUND_KEY.to_string(),
        }
    }
}
