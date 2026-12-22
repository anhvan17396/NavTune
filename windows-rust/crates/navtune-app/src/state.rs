use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use navtune_core::audio::{
    AppSessions, AppVolume, AudioDevice, AudioDevices, AudioEngine, AudioFormat, AutoPresetPolicy,
    ContentDetector, ContentKind, ContentResult, DefaultDevice, DeviceMonitor, DeviceTransport,
    EngineEvent, EngineState, LatencyMode, MediaCommand, MediaInfo, MediaWatcher, SessionWatcher,
    SpectrumModel, VolumeMirror, SPECTRUM_BAND_COUNT,
};
use crate::ui::theme::Color;
use navtune_core::model::preset::CUSTOM_ID;
use navtune_core::model::settings::GLOBAL_SOUND_KEY;
use navtune_core::model::sound::{BAND_COUNT, MAX_PARAMETRIC_BANDS};
use navtune_core::model::{
    tr, AppConfig, AppLanguage, AppRule, EQBand, EQMode, FilterKind, L10n, Preset, Recovery,
    SettingsStore, SoundSettings, SystemChanges,
};
use uuid::Uuid;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::{eConsole, eMultimedia, ERole};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::autostart::{is_process_running, AutoStart};
use crate::log;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CABLE_URL: &str = "https://vb-audio.com/Cable/";
pub const WEBSITE_URL: &str = "https://navtools.vn";
pub const WM_APP_WAKE: u32 = 0x8000 + 0x40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineIssue {
    None,
    NoVirtualDevice,
    VirtualDeviceBusy,
    NoOutputDevice,
    StartFailed,
    ConnectionLost,
    DefaultContested,
}

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub app_id: String,
    pub name: String,
    pub exe_path: Option<String>,
    pub is_playing: bool,
    pub is_running: bool,
    pub muted: bool,
    pub volume: f32,
}

pub enum AppMsg {
    Engine(EngineEvent),
    DevicesChanged,
    DefaultChanged(ERole, Option<String>),
    ContentDetected(u64, ContentResult),
    SessionCreated,
    RulesApplied {
        sequence: u64,
        ruled: HashSet<String>,
        restore: Vec<String>,
        originals: HashMap<String, AppVolume>,
        applied: HashSet<String>,
    },
    RunClosure(Box<dyn FnOnce() + Send>),
    MediaChanged(Option<MediaInfo>),
    ShowWindow,
    QuitApp,
}

#[derive(Clone)]
pub struct WakeChannel {
    hwnd_raw: usize,
    queue: Arc<Mutex<VecDeque<AppMsg>>>,
}

impl WakeChannel {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd_raw: hwnd.0 as usize,
            queue: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    pub fn send(&self, msg: AppMsg) {
        self.queue.lock().unwrap().push_back(msg);
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd_raw as *mut _)),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn drain(&self) -> Vec<AppMsg> {
        let mut q = self.queue.lock().unwrap();
        q.drain(..).collect()
    }
}

struct PresetTransition {
    from_gains: [f32; BAND_COUNT],
    to_gains: [f32; BAND_COUNT],
    from_preamp: f32,
    to_preamp: f32,
    step: usize,
    last_tick: Instant,
}

struct WatcherHolder {
    watcher: Option<SessionWatcher>,
}
unsafe impl Send for WatcherHolder {}

pub struct AppState {
    pub preview_mode: bool,
    pub wake: WakeChannel,
    pub config: AppConfig,
    pub changes: SystemChanges,
    pub engine: AudioEngine,
    pub spectrum: SpectrumModel,
    pub detector: ContentDetector,
    device_monitor: Option<DeviceMonitor>,
    watcher_tx: Option<std::sync::mpsc::Sender<WatcherCmd>>,
    volume_mirror: Option<VolumeMirror>,
    media_watcher: Option<MediaWatcher>,

    pub media: Option<MediaInfo>,
    pub media_revision: u64,
    pub media_paused_since: Option<Instant>,
    pub mini_dismissed: bool,
    pub auto_open_mini_requested: bool,
    pub auto_close_mini_requested: bool,
    pub smooth_palette: [Color; 3],
    pub target_palette: [Color; 3],
    pub smooth_bass: f32,
    pub smooth_vu_l: f32,
    pub smooth_vu_r: f32,
    pub vu_peak_l: f32,
    pub vu_peak_r: f32,
    pub anim_phase: f32,
    pub vinyl_angle: f32,
    pub vinyl_speed: f32,
    pub tonearm_pos: f32,
    pub mini_video_mode: bool,
    pub mini_video_crop: bool,
    pub mini_video_status: Option<String>,
    last_anim_tick: Instant,

    pub sound: SoundSettings,
    pub sound_revision: u64,
    pub bypass: bool,
    pub engine_state: EngineState,
    pub issue: EngineIssue,
    pub issue_detail: Option<String>,
    pub active_device: Option<AudioDevice>,
    pub virtual_device: Option<AudioDevice>,
    pub devices: Vec<AudioDevice>,
    pub apps: Vec<AppEntry>,

    pub welcome_requested: bool,
    pub preset_message: Option<String>,
    pub selected_band_id: Option<Uuid>,
    pub detected_content: Option<ContentKind>,
    pub sample_rate: f64,

    recovery_attempts: u32,
    engine_run_id: u64,
    ignore_default_until: Instant,
    default_retakes: VecDeque<Instant>,
    watched_device_ids: HashSet<String>,
    shutting_down: bool,
    release_pending: bool,
    detector_generation: u64,
    auto_policy: AutoPresetPolicy,
    transition: Option<PresetTransition>,

    rules_sequence: u64,
    rules_tx: Option<std::sync::mpsc::Sender<RulesJob>>,

    // Deadlines polled cleanly by the main Win32 message loop
    pub save_due: Option<Instant>,
    pub devices_due: Option<Instant>,
    pub rules_due: Option<Instant>,
    pub retry_due: Option<Instant>,
    pub wake_due: Option<Instant>,
    pub last_health: Instant,
    pub last_apps_refresh: Instant,
    pub dirty_ui: bool,
    pub dirty_tray: bool,
}

enum WatcherCmd {
    Restart,
    Stop,
}

struct RulesJob {
    sequence: u64,
    targets: HashMap<String, (bool, f32)>,
    ruled: HashSet<String>,
    restore: Vec<String>,
    originals: HashMap<String, AppVolume>,
}

impl AppState {
    pub fn new(wake: WakeChannel, preview_mode: bool) -> Self {
        let config = if preview_mode {
            AppConfig::default()
        } else {
            SettingsStore::load()
        };
        let changes = if preview_mode {
            SystemChanges::default()
        } else {
            Recovery::load()
        };
        L10n::apply(AppLanguage::parse(&config.language));

        let engine = AudioEngine::new();
        let wake_eng = wake.clone();
        engine.set_state_callback(Arc::new(move |ev| {
            wake_eng.send(AppMsg::Engine(ev));
        }));

        let detector = ContentDetector::new();
        let wake_det = wake.clone();
        detector.set_callbacks(
            Arc::new(move |gen_id, res| wake_det.send(AppMsg::ContentDetected(gen_id, res))),
            Arc::new(|msg| log::info(msg)),
        );

        let start_video = config.mini_art_style == "video";
        let mut st = Self {
            preview_mode,
            wake: wake.clone(),
            config,
            changes,
            engine,
            spectrum: SpectrumModel::new(),
            detector,
            device_monitor: None,
            watcher_tx: None,
            volume_mirror: None,
            media_watcher: None,
            media: None,
            media_revision: 0,
            media_paused_since: None,
            mini_dismissed: false,
            auto_open_mini_requested: false,
            auto_close_mini_requested: false,
            smooth_palette: [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE],
            target_palette: [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE],
            smooth_bass: 0.0,
            smooth_vu_l: 0.0,
            smooth_vu_r: 0.0,
            vu_peak_l: 0.0,
            vu_peak_r: 0.0,
            anim_phase: 0.0,
            vinyl_angle: 0.0,
            vinyl_speed: 0.0,
            tonearm_pos: 0.0,
            mini_video_mode: start_video,
            mini_video_crop: true,
            mini_video_status: None,
            last_anim_tick: Instant::now(),
            sound: SoundSettings::default(),
            sound_revision: 1,
            bypass: false,
            engine_state: EngineState::Off,
            issue: EngineIssue::None,
            issue_detail: None,
            active_device: None,
            virtual_device: None,
            devices: Vec::new(),
            apps: Vec::new(),
            welcome_requested: false,
            preset_message: None,
            selected_band_id: None,
            detected_content: None,
            sample_rate: 48000.0,
            recovery_attempts: 0,
            engine_run_id: 0,
            ignore_default_until: Instant::now(),
            default_retakes: VecDeque::new(),
            watched_device_ids: HashSet::new(),
            shutting_down: false,
            release_pending: false,
            detector_generation: 0,
            auto_policy: AutoPresetPolicy::new(),
            transition: None,
            rules_sequence: 0,
            rules_tx: None,
            save_due: None,
            devices_due: None,
            rules_due: None,
            retry_due: None,
            wake_due: None,
            last_health: Instant::now(),
            last_apps_refresh: Instant::now() - Duration::from_secs(10),
            dirty_ui: true,
            dirty_tray: true,
        };

        if preview_mode {
            st.populate_preview_data();
            st.load_sound();
            st.restart_engine(false);
            return st;
        }

        // Background worker for per-app volume/mute rules (MTA thread)
        let (rtx, rrx) = std::sync::mpsc::channel::<RulesJob>();
        let wake_rules = wake.clone();
        thread::Builder::new()
            .name("NavTune app rules".into())
            .spawn(move || {
                navtune_core::audio::com_audio::ensure_com();
                while let Ok(mut job) = rrx.recv() {
                    // Coalesce rapid drags to newest job
                    while let Ok(newer) = rrx.try_recv() {
                        job = newer;
                    }
                    let mut originals = job.originals;
                    let applied = AppSessions::apply(&job.targets, Some(&mut originals));
                    wake_rules.send(AppMsg::RulesApplied {
                        sequence: job.sequence,
                        ruled: job.ruled,
                        restore: job.restore,
                        originals,
                        applied,
                    });
                }
            })
            .ok();
        st.rules_tx = Some(rtx);

        // Background MTA worker owning SessionWatcher
        let (wtx, wrx) = std::sync::mpsc::channel::<WatcherCmd>();
        let wake_sess = wake.clone();
        thread::Builder::new()
            .name("NavTune session watcher".into())
            .spawn(move || {
                navtune_core::audio::com_audio::ensure_com();
                let mut holder = WatcherHolder { watcher: None };
                while let Ok(cmd) = wrx.recv() {
                    match cmd {
                        WatcherCmd::Restart => {
                            holder.watcher = None;
                            let w = wake_sess.clone();
                            holder.watcher = Some(SessionWatcher::new(Arc::new(move || {
                                w.send(AppMsg::SessionCreated);
                            })));
                        }
                        WatcherCmd::Stop => {
                            holder.watcher = None;
                            break;
                        }
                    }
                }
            })
            .ok();
        st.watcher_tx = Some(wtx);

        st.refresh_devices();
        st.active_device = st.resolve_active_device();
        st.virtual_device = AudioDevices::pick_virtual_device(
            &st.devices,
            st.config.virtual_device_id.as_deref(),
        )
        .cloned();
        st.load_sound();

        if !st.should_run() && !st.changes.is_empty() {
            Recovery::undo(&mut st.changes);
        }

        let wake_dev1 = wake.clone();
        let wake_dev2 = wake;
        match DeviceMonitor::new(
            Arc::new(move || wake_dev1.send(AppMsg::DevicesChanged)),
            Arc::new(move |role, id| {
                if role == eMultimedia {
                    wake_dev2.send(AppMsg::DefaultChanged(role, id));
                }
            }),
        ) {
            Ok(mon) => st.device_monitor = Some(mon),
            Err(e) => log::error(format!("Device notifications unavailable: {e}")),
        }

        st.restart_session_watcher();
        let wake_media = st.wake.clone();
        st.media_watcher = Some(MediaWatcher::start(Arc::new(move |info| {
            wake_media.send(AppMsg::MediaChanged(info));
        })));
        if AutoStart::is_enabled() {
            AutoStart::refresh();
        }
        st.restart_engine(false);
        st
    }

    fn populate_preview_data(&mut self) {
        self.devices = vec![
            AudioDevice {
                id: "dev-hdmi".into(),
                name: "LG ULTRAFINE (NVIDIA High Definition Audio)".into(),
                adapter_name: "NVIDIA".into(),
                state: 1,
                transport: DeviceTransport::Hdmi,
                form_factor: 9,
                format: None,
            },
            AudioDevice {
                id: "dev-spdif".into(),
                name: "Realtek Digital Output (Realtek(R) Audio)".into(),
                adapter_name: "Realtek".into(),
                state: 1,
                transport: DeviceTransport::Spdif,
                form_factor: 8,
                format: None,
            },
            AudioDevice {
                id: "dev-bt".into(),
                name: "Speakers (HK Aura Studio 4)".into(),
                adapter_name: "Bluetooth".into(),
                state: 1,
                transport: DeviceTransport::Bluetooth,
                form_factor: 1,
                format: Some(AudioFormat {
                    sample_rate: 48000,
                    channels: 2,
                    bits_per_sample: 32,
                    block_align: 8,
                    is_float: true,
                    channel_mask: 3,
                }),
            },
            AudioDevice {
                id: "dev-cable".into(),
                name: "CABLE Input (VB-Audio Virtual Cable)".into(),
                adapter_name: "VB-Audio".into(),
                state: 1,
                transport: DeviceTransport::Virtual,
                form_factor: 1,
                format: None,
            },
        ];
        self.active_device = Some(self.devices[2].clone());
        self.virtual_device = Some(self.devices[3].clone());
        self.apps = vec![
            AppEntry {
                app_id: "spotify.exe".into(),
                name: "Spotify".into(),
                exe_path: None,
                is_playing: true,
                is_running: true,
                muted: false,
                volume: 1.0,
            },
            AppEntry {
                app_id: "chrome.exe".into(),
                name: "Google Chrome".into(),
                exe_path: None,
                is_playing: true,
                is_running: true,
                muted: false,
                volume: 0.85,
            },
            AppEntry {
                app_id: "discord.exe".into(),
                name: "Discord".into(),
                exe_path: None,
                is_playing: false,
                is_running: true,
                muted: true,
                volume: 1.0,
            },
        ];
        self.media = Some(MediaInfo {
            title: "Chúng Ta Của Tương Lai".into(),
            artist: "Sơn Tùng M-TP".into(),
            source: "Spotify".into(),
            source_id: "Spotify.exe".into(),
            is_playing: true,
            thumbnail: Some(Arc::new(make_preview_album_bmp())),
        });
        self.media_revision = 1;
        self.smooth_bass = 0.52;
        self.vinyl_angle = 0.42;
        self.tonearm_pos = 1.0;
    }

    // --- Queries ---

    pub fn should_run(&self) -> bool {
        self.config.has_onboarded && self.config.is_on
    }

    pub fn is_on(&self) -> bool {
        self.config.is_on && self.config.has_onboarded
    }

    pub fn is_welcome_visible(&self) -> bool {
        !self.config.has_onboarded || self.welcome_requested
    }

    pub fn is_active(&self) -> bool {
        self.engine_state != EngineState::Off
    }

    pub fn is_processing(&self) -> bool {
        self.engine_state == EngineState::Running
    }

    pub fn has_transition(&self) -> bool {
        self.transition.is_some()
    }

    pub fn output_level(&self) -> f32 {
        if self.is_processing() {
            self.engine.processor().current_output_level()
        } else {
            0.0
        }
    }

    pub fn recent_waveform(&self, out: &mut [f32]) -> bool {
        if self.is_processing() {
            self.engine.processor().copy_recent_samples(out);
            true
        } else {
            false
        }
    }

    pub fn gain_reduction_db(&self) -> f32 {
        if self.is_processing() {
            self.engine.processor().current_gain_reduction_db()
        } else {
            0.0
        }
    }

    pub fn spectrum_bands(&mut self) -> (&[f32; SPECTRUM_BAND_COUNT], &[f32; SPECTRUM_BAND_COUNT]) {
        let now = Instant::now();
        if self.is_processing() {
            let proc = self.engine.processor();
            self.spectrum.update(now, Some(&proc), self.sample_rate)
        } else {
            self.spectrum.update(now, None, self.sample_rate)
        }
    }

    pub fn all_presets(&self) -> Vec<Preset> {
        let mut out = Preset::built_ins().to_vec();
        out.extend(self.config.user_presets.iter().cloned());
        out
    }

    pub fn current_preset_name(&self) -> String {
        if let Some(p) = Preset::built_ins().iter().find(|p| p.id == self.sound.preset_id) {
            return p.display_name().to_string();
        }
        if let Some(p) = self.config.user_presets.iter().find(|p| p.id == self.sound.preset_id) {
            return p.display_name().to_string();
        }
        tr("Tuỳ chỉnh", "Custom").to_string()
    }

    pub fn status_text(&self) -> &'static str {
        if !self.is_on() {
            tr("Đang tắt", "Off")
        } else if self.issue != EngineIssue::None {
            tr("Có lỗi", "Error")
        } else if self.bypass {
            tr("Bản gốc", "Original")
        } else {
            match self.engine_state {
                EngineState::Standby => tr("Chờ âm thanh", "Standby"),
                EngineState::Running => tr("Đang hoạt động", "Active"),
                EngineState::Off => tr("Đang khởi động", "Starting"),
            }
        }
    }

    pub fn status_rgb(&self) -> (u8, u8, u8) {
        if !self.is_on() {
            (138, 138, 150)
        } else if self.issue != EngineIssue::None {
            (240, 140, 30)
        } else if self.bypass {
            (48, 138, 248)
        } else {
            match self.engine_state {
                EngineState::Standby => (20, 184, 166),
                EngineState::Running => (34, 197, 94),
                EngineState::Off => (138, 138, 150),
            }
        }
    }

    pub fn tray_tooltip(&self) -> String {
        if self.is_on() {
            format!("NavTune · {} · {}", self.status_text(), self.current_preset_name())
        } else {
            format!("NavTune · {}", self.status_text())
        }
    }

    pub fn issue_text(&self) -> Option<String> {
        let device = self.active_device.as_ref().map(|d| d.name.as_str()).unwrap_or("");
        let detail = self.issue_detail.as_deref().unwrap_or("");
        match self.issue {
            EngineIssue::None => None,
            EngineIssue::NoVirtualDevice => Some(tr(
                "Chưa có thiết bị âm thanh ảo để NavTune nhận âm thanh của mọi ứng dụng. Hãy cài VB-CABLE (miễn phí), sau đó bấm “Thử lại”. Máy đã cài FxSound thì NavTune dùng được thiết bị ảo của FxSound.",
                "NavTune needs a virtual audio device to receive the sound of every app. Install VB-CABLE (free), then click “Try again”. If FxSound is installed, NavTune can use FxSound's virtual device.",
            ).to_string()),
            EngineIssue::VirtualDeviceBusy => Some(if L10n::is_vietnamese() {
                format!("{detail} đang chạy. Hai ứng dụng chỉnh âm chạy cùng lúc sẽ tranh nhau loa mặc định và phát tiếng hai lần. Hãy thoát {detail} (chuột phải biểu tượng ở khay → Exit), NavTune sẽ tự bật lại.")
            } else {
                format!("{detail} is running. Two sound enhancers at once fight over the default speaker and play everything twice. Quit {detail} (right-click its tray icon → Exit) and NavTune turns back on by itself.")
            }),
            EngineIssue::DefaultContested => Some(tr(
                "Một ứng dụng khác liên tục đổi loa mặc định của Windows (ví dụ Voicemeeter, SoundSwitch hay một ứng dụng chỉnh âm khác), nên NavTune đã tạm dừng. Hãy tắt ứng dụng đó rồi bấm “Thử lại”.",
                "Another app keeps changing the Windows default speaker (Voicemeeter, SoundSwitch or another sound enhancer, for example), so NavTune paused. Close that app, then click “Try again”.",
            ).to_string()),
            EngineIssue::NoOutputDevice => Some(tr(
                "Không tìm thấy loa hoặc tai nghe nào để phát âm thanh.",
                "No speakers or headphones found to play sound.",
            ).to_string()),
            EngineIssue::StartFailed => Some(if L10n::is_vietnamese() {
                format!("Không khởi động được ({detail}). Thiết bị “{device}” có thể chưa sẵn sàng hoặc đang bị ứng dụng khác chiếm riêng.")
            } else {
                format!("Couldn't start ({detail}). “{device}” may not be ready or may be held exclusively by another app.")
            }),
            EngineIssue::ConnectionLost => Some(if L10n::is_vietnamese() {
                format!("Mất kết nối với “{device}”. Hãy tắt rồi bật lại NavTune.")
            } else {
                format!("Lost connection to “{device}”. Turn NavTune off and on again.")
            }),
        }
    }

    pub fn active_device_name(&self) -> &str {
        self.active_device
            .as_ref()
            .map(|d| d.name.as_str())
            .unwrap_or_else(|| tr("Không có thiết bị", "No device"))
    }

    pub fn virtual_device_name(&self) -> &str {
        self.virtual_device
            .as_ref()
            .map(|d| d.name.as_str())
            .unwrap_or_else(|| tr("Chưa có", "None"))
    }

    pub fn sample_rate_text(&self) -> String {
        if self.sample_rate > 0.0 {
            format!("{:.1} kHz", self.sample_rate / 1000.0)
        } else {
            "—".to_string()
        }
    }

    pub fn latency_text(&self) -> String {
        if let Some(info) = self.engine.info() {
            if self.is_active() {
                return format!("≈ {:.0} ms", info.latency_ms);
            }
        }
        if self.preview_mode {
            return "≈ 65 ms".to_string();
        }
        "—".to_string()
    }

    pub fn onboarding_note(&self) -> String {
        if let Some(ref dev) = self.virtual_device {
            if L10n::is_vietnamese() {
                format!("NavTune đặt thiết bị ảo “{}” làm loa mặc định để nhận âm thanh của mọi ứng dụng, xử lý rồi phát ra loa hoặc tai nghe của anh. Tắt NavTune là Windows trở lại như cũ. Âm thanh chỉ xử lý trên máy, không ghi lại.", dev.name)
            } else {
                format!("NavTune makes the virtual device “{}” the default speaker to receive every app's sound, processes it and plays it on your speakers or headphones. Turn NavTune off and Windows is back to normal. Audio is processed only on this PC and never recorded.", dev.name)
            }
        } else {
            tr(
                "NavTune cần một thiết bị âm thanh ảo để nhận âm thanh của mọi ứng dụng. Hãy cài VB-CABLE (miễn phí, chỉ vài giây), rồi bấm “Bắt đầu sử dụng”.",
                "NavTune needs a virtual audio device to receive every app's sound. Install VB-CABLE (free, takes seconds), then click “Get started”.",
            ).to_string()
        }
    }

    pub fn real_devices(&self) -> Vec<&AudioDevice> {
        self.devices
            .iter()
            .filter(|d| d.is_active() && !d.is_virtual())
            .collect()
    }

    pub fn virtual_devices(&self) -> Vec<&AudioDevice> {
        self.devices
            .iter()
            .filter(|d| d.is_active() && d.is_virtual())
            .collect()
    }

    pub fn has_saved_settings(&self, device_id: &str) -> bool {
        self.config.sound.contains_key(device_id)
    }

    pub fn quick_mute_apps(&self) -> Vec<&AppEntry> {
        self.apps
            .iter()
            .filter(|a| a.is_playing || a.muted)
            .collect()
    }

    pub fn detected_content_text(&self) -> &'static str {
        self.detected_content
            .map(|k| k.title())
            .unwrap_or_else(|| tr("Đang nghe…", "Listening…"))
    }

    pub fn selected_band(&self) -> Option<&EQBand> {
        if let Some(id) = self.selected_band_id {
            if let Some(b) = self.sound.bands.iter().find(|b| b.id == id) {
                return Some(b);
            }
        }
        self.sound.bands.first()
    }

    // --- Mutations ---

    pub fn set_is_on(&mut self, value: bool) {
        if value && !self.config.has_onboarded {
            self.complete_onboarding();
            return;
        }
        if self.config.is_on == value {
            return;
        }
        self.config.is_on = value;
        if !value && self.bypass {
            self.bypass = false;
            self.detector.set_paused(false);
        }
        self.schedule_save();
        self.restart_engine(false);
        self.mark_dirty();
    }

    pub fn set_bypass(&mut self, value: bool) {
        if self.bypass == value {
            return;
        }
        self.bypass = value;
        self.push_params();
        self.detector.set_paused(value);
        self.mark_dirty();
    }

    pub fn complete_onboarding(&mut self) {
        let was_running = self.should_run();
        self.welcome_requested = false;
        self.config.has_onboarded = true;
        self.config.is_on = true;
        self.schedule_save();
        if !was_running || !self.engine.is_active() {
            self.restart_engine(false);
        }
        self.mark_dirty();
    }

    pub fn set_auto_preset(&mut self, value: bool) {
        if self.config.auto_preset == value {
            return;
        }
        self.config.auto_preset = value;
        self.detected_content = None;
        self.schedule_save();
        self.reset_detector(!value);
        self.mark_dirty();
    }

    pub fn set_language(&mut self, lang: AppLanguage) {
        if self.config.language == lang.code() {
            return;
        }
        self.config.language = lang.code().to_string();
        L10n::apply(lang);
        self.schedule_save();
        self.mark_dirty();
    }

    pub fn set_close_to_tray(&mut self, value: bool) {
        if self.config.close_to_tray == value {
            return;
        }
        self.config.close_to_tray = value;
        self.schedule_save();
        self.dirty_ui = true;
    }

    pub fn set_dynamic_background(&mut self, value: bool) {
        if self.config.dynamic_background == value {
            return;
        }
        self.config.dynamic_background = value;
        self.schedule_save();
        self.dirty_ui = true;
    }

    pub fn set_auto_mini_player(&mut self, value: bool) {
        if self.config.auto_mini_player == value {
            return;
        }
        self.config.auto_mini_player = value;
        if value {
            self.mini_dismissed = false;
            if self.has_playing_media() {
                self.auto_open_mini_requested = true;
            }
        }
        self.schedule_save();
        self.dirty_ui = true;
    }

    pub fn set_mini_pos(&mut self, x: i32, y: i32) {
        if self.config.mini_pos_x == Some(x) && self.config.mini_pos_y == Some(y) {
            return;
        }
        self.config.mini_pos_x = Some(x);
        self.config.mini_pos_y = Some(y);
        self.schedule_save();
    }

    pub fn set_theme_style(&mut self, style: &str) {
        if self.config.theme_style == style {
            return;
        }
        self.config.theme_style = style.to_string();
        self.schedule_save();
        self.dirty_ui = true;
    }

    pub fn cycle_theme_style(&mut self) {
        let next = crate::ui::theme::ThemeStyle::parse(&self.config.theme_style).next();
        self.set_theme_style(next.code());
    }

    pub fn set_mini_art_style(&mut self, style: &str) {
        if self.config.mini_art_style != style {
            self.config.mini_art_style = style.to_string();
            self.schedule_save();
        }
        self.mini_video_mode = style == "video";
        self.dirty_ui = true;
    }

    pub fn set_mini_visualizer_style(&mut self, style: &str) {
        let normalized = match style {
            "wmp_green" | "vu_meter" | "oscilloscope" | "mirror" | "radial" | "ribbons"
            | "soundcloud" => style,
            _ => "bars",
        };
        if self.config.mini_visualizer_style != normalized {
            self.config.mini_visualizer_style = normalized.to_string();
            self.schedule_save();
        }
        self.dirty_ui = true;
    }

    pub fn cycle_mini_visualizer_style(&mut self) {
        const ORDER: [&str; 8] = [
            "bars",
            "wmp_green",
            "vu_meter",
            "oscilloscope",
            "mirror",
            "radial",
            "ribbons",
            "soundcloud",
        ];
        let idx = ORDER
            .iter()
            .position(|&s| s == self.config.mini_visualizer_style.as_str())
            .unwrap_or(0);
        let next = ORDER[(idx + 1) % ORDER.len()];
        self.set_mini_visualizer_style(next);
    }

    pub fn set_mini_portrait(&mut self, value: bool) {
        if self.config.mini_portrait != value {
            self.config.mini_portrait = value;
            self.schedule_save();
        }
        self.dirty_ui = true;
    }

    pub fn toggle_mini_portrait(&mut self) {
        self.set_mini_portrait(!self.config.mini_portrait);
    }

    pub fn set_media_fast_poll(&self, fast: bool) {
        if let Some(ref w) = self.media_watcher {
            w.set_fast_poll(fast);
        }
    }

    pub fn has_playing_media(&self) -> bool {
        self.media.as_ref().map(|m| m.is_playing).unwrap_or(false)
    }

    pub fn media_toggle_play(&mut self) {
        if self.preview_mode {
            if let Some(ref mut m) = self.media {
                m.is_playing = !m.is_playing;
            }
            self.dirty_ui = true;
            return;
        }
        if let Some(ref w) = self.media_watcher {
            w.send(MediaCommand::TogglePlayPause);
            if let Some(ref mut m) = self.media {
                m.is_playing = !m.is_playing;
            }
            self.dirty_ui = true;
        }
    }

    pub fn media_next(&mut self) {
        if let Some(ref w) = self.media_watcher {
            w.send(MediaCommand::Next);
        }
    }

    pub fn media_prev(&mut self) {
        if let Some(ref w) = self.media_watcher {
            w.send(MediaCommand::Previous);
        }
    }

    pub fn cycle_next_preset(&mut self) {
        let all = self.all_presets();
        if all.is_empty() {
            return;
        }
        let next_idx = all
            .iter()
            .position(|p| p.id == self.sound.preset_id)
            .map(|i| (i + 1) % all.len())
            .unwrap_or(0);
        self.apply_preset(&all[next_idx], false);
    }

    pub fn palette_is_morphing(&self) -> bool {
        for i in 0..3 {
            let a = self.smooth_palette[i];
            let b = self.target_palette[i];
            if (a.r - b.r).abs() > 0.008
                || (a.g - b.g).abs() > 0.008
                || (a.b - b.b).abs() > 0.008
            {
                return true;
            }
        }
        false
    }

    pub fn needs_live_animation(&self) -> bool {
        self.is_processing()
            || self.has_transition()
            || self.has_playing_media()
            || self.vinyl_speed > 0.015
            || (self.tonearm_pos > 0.015 && self.tonearm_pos < 0.985)
            || (self.config.dynamic_background
                && (self.palette_is_morphing() || self.smooth_bass > 0.015))
    }

    pub fn step_ambient_visuals(&mut self, cover_palette: Option<[Color; 3]>) {
        let target = cover_palette.unwrap_or_else(|| preset_palette(&self.sound.preset_id));
        self.target_palette = target;

        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_anim_tick)
            .as_secs_f32()
            .clamp(0.0, 0.1);
        self.last_anim_tick = now;

        if self.preview_mode {
            self.smooth_palette = target;
            self.smooth_bass = 0.54;
            self.smooth_vu_l = 0.68;
            self.smooth_vu_r = 0.63;
            self.vu_peak_l = 0.72;
            self.vu_peak_r = 0.66;
            self.tonearm_pos = 1.0;
            return;
        }

        let color_t = (dt * 4.5).clamp(0.04, 0.35);
        for i in 0..3 {
            self.smooth_palette[i] = self.smooth_palette[i].lerp(target[i], color_t);
        }

        self.anim_phase = (self.anim_phase + dt * 2.2) % std::f32::consts::TAU;
        let is_playing = self.has_playing_media();
        let target_speed = if is_playing { 0.62 } else { 0.0 };
        self.vinyl_speed += (target_speed - self.vinyl_speed) * (dt * 3.8).clamp(0.04, 0.30);
        if self.vinyl_speed < 0.004 && target_speed == 0.0 {
            self.vinyl_speed = 0.0;
        }
        self.vinyl_angle = (self.vinyl_angle + self.vinyl_speed * dt) % std::f32::consts::TAU;

        let target_arm = if is_playing { 1.0 } else { 0.0 };
        self.tonearm_pos += (target_arm - self.tonearm_pos) * (dt * 6.5).clamp(0.06, 0.40);
        if (self.tonearm_pos - target_arm).abs() < 0.005 {
            self.tonearm_pos = target_arm;
        }

        let raw_bass = if self.is_processing() {
            self.spectrum.bass_energy()
        } else if is_playing {
            0.22 + 0.14 * (self.anim_phase * 1.35).sin().abs()
        } else {
            0.0
        };
        let bass_t = if raw_bass > self.smooth_bass {
            (dt * 12.0).clamp(0.12, 0.55)
        } else {
            (dt * 5.0).clamp(0.05, 0.25)
        };
        self.smooth_bass += (raw_bass - self.smooth_bass) * bass_t;
        if self.smooth_bass < 0.004 && raw_bass == 0.0 {
            self.smooth_bass = 0.0;
        }

        let (raw_vu_l, raw_vu_r) = if self.is_processing() {
            let (l, r) = self.engine.processor().current_output_levels_lr();
            let to_vu = |lin: f32| -> f32 {
                if lin <= 1e-4 {
                    0.0
                } else {
                    let db = 20.0 * lin.log10();
                    ((db + 36.0) / 36.0).clamp(0.0, 1.0)
                }
            };
            (to_vu(l), to_vu(r))
        } else if is_playing {
            let l = 0.42 + 0.24 * (self.anim_phase * 1.45).sin().abs() + 0.08 * (self.anim_phase * 3.1).cos();
            let r = 0.40 + 0.24 * (self.anim_phase * 1.45 + 0.55).sin().abs() + 0.08 * (self.anim_phase * 2.7).sin();
            (l.clamp(0.0, 0.92), r.clamp(0.0, 0.92))
        } else {
            (0.0, 0.0)
        };
        let step_vu = |cur: &mut f32, pk: &mut f32, target_v: f32| {
            let t = if target_v > *cur {
                (dt * 15.0).clamp(0.14, 0.60)
            } else {
                (dt * 5.2).clamp(0.05, 0.22)
            };
            *cur += (target_v - *cur) * t;
            if *cur < 0.003 && target_v == 0.0 {
                *cur = 0.0;
            }
            if target_v >= *pk {
                *pk = target_v;
            } else {
                *pk = (*pk - dt * 0.45).max(*cur).max(0.0);
            }
        };
        step_vu(&mut self.smooth_vu_l, &mut self.vu_peak_l, raw_vu_l);
        step_vu(&mut self.smooth_vu_r, &mut self.vu_peak_r, raw_vu_r);
    }

    pub fn take_tray_hint(&mut self) -> bool {
        if self.config.tray_hint_shown {
            return false;
        }
        self.config.tray_hint_shown = true;
        self.schedule_save();
        true
    }

    pub fn set_per_device_profiles(&mut self, value: bool) {
        if self.config.per_device_profiles == value {
            return;
        }
        self.config.per_device_profiles = value;
        self.schedule_save();
        self.load_sound();
        self.mark_dirty();
    }

    pub fn set_preferred_device(&mut self, device_id: Option<String>) {
        if self.config.preferred_device_id == device_id {
            return;
        }
        self.config.preferred_device_id = device_id;
        self.schedule_save();
        self.devices_changed();
        self.mark_dirty();
    }

    pub fn set_virtual_device(&mut self, device_id: String) {
        if self.config.virtual_device_id.as_deref() == Some(device_id.as_str()) {
            return;
        }
        self.config.virtual_device_id = Some(device_id);
        self.schedule_save();
        self.restart_engine(false);
        self.mark_dirty();
    }

    pub fn set_latency(&mut self, mode: LatencyMode) {
        if self.config.latency == mode {
            return;
        }
        self.config.latency = mode;
        self.schedule_save();
        self.restart_engine(false);
        self.mark_dirty();
    }

    pub fn set_preamp(&mut self, value: f32) {
        self.transition = None;
        let snapped = snap(value, 0.5, -12.0, 6.0);
        if (self.sound.preamp - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.preamp = snapped;
        self.on_sound_mutated();
    }

    pub fn set_bass(&mut self, value: f32) {
        let snapped = snap(value, 0.5, -12.0, 12.0);
        if (self.sound.bass - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.bass = snapped;
        self.on_sound_mutated();
    }

    pub fn set_clarity(&mut self, value: f32) {
        let snapped = snap(value, 0.5, -12.0, 12.0);
        if (self.sound.clarity - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.clarity = snapped;
        self.on_sound_mutated();
    }

    pub fn set_width(&mut self, value: f32) {
        let snapped = snap(value, 0.05, 0.0, 2.0);
        if (self.sound.width - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.width = snapped;
        self.on_sound_mutated();
    }

    pub fn set_loudness(&mut self, value: f32) {
        let snapped = snap(value, 0.05, 0.0, 1.0);
        if (self.sound.loudness - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.loudness = snapped;
        self.on_sound_mutated();
    }

    pub fn set_boost(&mut self, value: f32) {
        let snapped = snap(value, 0.5, 0.0, 12.0);
        if (self.sound.boost - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.boost = snapped;
        self.on_sound_mutated();
    }

    pub fn set_vocal(&mut self, value: f32) {
        let snapped = snap(value, 0.05, 0.0, 1.0);
        if (self.sound.vocal - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.vocal = snapped;
        self.on_sound_mutated();
    }

    pub fn set_warmth(&mut self, value: f32) {
        let snapped = snap(value, 0.05, 0.0, 1.0);
        if (self.sound.warmth - snapped).abs() < 1e-6 {
            return;
        }
        self.sound.warmth = snapped;
        self.on_sound_mutated();
    }

    pub fn apply_studio_enhance(&mut self) {
        self.sound.apply_studio_enhance();
        self.on_sound_mutated();
    }

    pub fn set_gain(&mut self, band: usize, value: f32) {
        let g = snap(value, 0.5, -12.0, 12.0);
        if (self.sound.gains[band] - g).abs() < 1e-6 {
            return;
        }
        self.begin_manual_eq_edit();
        self.sound.gains[band] = g;
        self.on_sound_mutated();
    }

    pub fn set_eq_mode(&mut self, mode: EQMode) {
        if self.sound.mode == mode {
            return;
        }
        self.begin_manual_eq_edit();
        self.sound.mode = mode;
        if mode == EQMode::Parametric && self.selected_band_id.is_none() {
            self.selected_band_id = self.sound.bands.first().map(|b| b.id);
        }
        self.on_sound_mutated();
    }

    pub fn update_band<F: FnOnce(&mut EQBand)>(&mut self, id: Uuid, f: F) {
        let Some(idx) = self.sound.bands.iter().position(|b| b.id == id) else {
            return;
        };
        let mut probe = self.sound.bands[idx].clone();
        f(&mut probe);
        if probe == self.sound.bands[idx] {
            return;
        }
        self.begin_manual_eq_edit();
        self.sound.bands[idx] = probe;
        self.on_sound_mutated();
    }

    pub fn add_band(&mut self) {
        if self.sound.bands.len() >= MAX_PARAMETRIC_BANDS {
            return;
        }
        let mut freqs: Vec<f64> = self.sound.bands.iter().map(|b| b.frequency).collect();
        freqs.sort_by(|a, b| a.total_cmp(b));
        let mut used = Vec::with_capacity(freqs.len() + 2);
        used.push(20.0_f64.log10());
        for f in freqs {
            used.push(f.max(20.0).log10());
        }
        used.push(20000.0_f64.log10());
        let mut best_w = 0.0;
        let mut best_c = 3.0;
        for w in used.windows(2) {
            let span = w[1] - w[0];
            if span > best_w {
                best_w = span;
                best_c = (w[0] + w[1]) * 0.5;
            }
        }
        let band = EQBand {
            id: Uuid::new_v4(),
            kind: FilterKind::Peak,
            frequency: 10.0_f64.powf(best_c).round(),
            gain: 0.0,
            q: 1.0,
            enabled: true,
        };
        let id = band.id;
        self.begin_manual_eq_edit();
        self.sound.bands.push(band);
        self.selected_band_id = Some(id);
        self.on_sound_mutated();
    }

    pub fn remove_band(&mut self, id: Uuid) {
        if self.sound.bands.len() <= 1 {
            return;
        }
        self.begin_manual_eq_edit();
        self.sound.bands.retain(|b| b.id != id);
        self.selected_band_id = self.sound.bands.first().map(|b| b.id);
        self.on_sound_mutated();
    }

    pub fn apply_preset(&mut self, preset: &Preset, automatic: bool) {
        if !automatic && self.config.auto_preset {
            self.set_auto_preset(false);
        }
        self.transition = None;
        if automatic && self.sound.mode == EQMode::Graphic && preset.bands.is_none() {
            self.sound.preset_id = preset.id.clone();
            let to_gains = preset.gains_array();
            self.transition = Some(PresetTransition {
                from_gains: self.sound.gains,
                to_gains,
                from_preamp: self.sound.preamp,
                to_preamp: preset.preamp,
                step: 0,
                last_tick: Instant::now(),
            });
            self.on_sound_mutated();
            return;
        }
        self.sound.preset_id = preset.id.clone();
        self.sound.gains = preset.gains_array();
        self.sound.preamp = preset.preamp;
        if let Some(ref bands) = preset.bands {
            self.sound.mode = EQMode::Parametric;
            self.sound.bands = bands.clone();
            self.selected_band_id = self.sound.bands.first().map(|b| b.id);
        } else {
            self.sound.mode = EQMode::Graphic;
        }
        self.on_sound_mutated();
    }

    pub fn apply_preset_by_id(&mut self, id: &str) {
        if let Some(p) = self.all_presets().into_iter().find(|p| p.id == id) {
            self.apply_preset(&p, false);
        }
    }

    pub fn reset_eq(&mut self) {
        if self.sound.mode == EQMode::Parametric {
            self.begin_manual_eq_edit();
            self.sound.bands = SoundSettings::default_bands();
            self.selected_band_id = self.sound.bands.first().map(|b| b.id);
            self.on_sound_mutated();
        } else {
            let flat = Preset::built_ins()[0].clone();
            self.apply_preset(&flat, false);
        }
    }

    pub fn reset_effects(&mut self) {
        self.sound.reset_effects();
        self.on_sound_mutated();
    }

    pub fn reset_all_sound(&mut self) {
        self.transition = None;
        self.config.sound.clear();
        self.sound = SoundSettings::default();
        self.selected_band_id = self.sound.bands.first().map(|b| b.id);
        self.on_sound_mutated();
    }

    pub fn save_current_as_preset(&mut self, name: &str) {
        let trimmed = name.trim();
        let final_name = if trimmed.is_empty() {
            tr("Preset của tôi", "My preset").to_string()
        } else {
            trimmed.to_string()
        };
        let bands = if self.sound.mode == EQMode::Parametric {
            Some(self.sound.bands.clone())
        } else {
            None
        };
        let preset = Preset::user(final_name, &self.sound.gains, self.sound.preamp, bands);
        self.sound.preset_id = preset.id.clone();
        self.config.user_presets.push(preset);
        self.on_sound_mutated();
    }

    pub fn rename_preset(&mut self, id: &str, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(p) = self.config.user_presets.iter_mut().find(|p| p.id == id) {
            if p.name != trimmed {
                p.name = trimmed.to_string();
                self.schedule_save();
                self.mark_dirty();
            }
        }
    }

    pub fn delete_preset(&mut self, id: &str) {
        let before = self.config.user_presets.len();
        self.config.user_presets.retain(|p| p.id != id);
        if self.config.user_presets.len() == before {
            return;
        }
        if self.sound.preset_id == id {
            self.sound.preset_id = CUSTOM_ID.to_string();
        }
        self.on_sound_mutated();
    }

    pub fn import_presets(&mut self, path: &Path) {
        match fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<Preset>>(&s).ok())
        {
            Some(list) => {
                let mut count = 0usize;
                for p in list {
                    if p.gains.len() != BAND_COUNT {
                        continue;
                    }
                    let name = if p.name.trim().is_empty() {
                        tr("Preset nhập", "Imported preset").to_string()
                    } else {
                        p.name.clone()
                    };
                    let arr = p.gains_array();
                    self.config
                        .user_presets
                        .push(Preset::user(name, &arr, p.preamp, p.bands));
                    count += 1;
                }
                self.schedule_save();
                self.preset_message = Some(if L10n::is_vietnamese() {
                    format!("Đã nhập {count} preset.")
                } else {
                    format!("Imported {count} presets.")
                });
            }
            None => {
                self.preset_message = Some(tr("File không hợp lệ.", "Invalid file.").to_string());
            }
        }
        self.dirty_ui = true;
    }

    pub fn export_presets(&mut self, path: &Path) {
        match serde_json::to_string_pretty(&self.config.user_presets)
            .ok()
            .and_then(|s| fs::write(path, s).ok())
        {
            Some(()) => {
                let n = self.config.user_presets.len();
                self.preset_message = Some(if L10n::is_vietnamese() {
                    format!("Đã xuất {n} preset.")
                } else {
                    format!("Exported {n} presets.")
                });
            }
            None => {
                self.preset_message = Some(tr("Không xuất được file.", "Export failed.").to_string());
            }
        }
        self.dirty_ui = true;
    }

    // --- Per-app rules ---

    pub fn set_app_muted(&mut self, app_id: &str, name: &str, muted: bool) {
        self.update_app_rule(app_id, name, |r| r.muted = muted);
    }

    pub fn set_app_volume(&mut self, app_id: &str, name: &str, volume: f32) {
        self.update_app_rule(app_id, name, |r| r.volume = volume.clamp(0.0, 1.0));
    }

    fn update_app_rule<F: FnOnce(&mut AppRule)>(&mut self, app_id: &str, name: &str, f: F) {
        let mut rule = self
            .config
            .app_rules
            .iter()
            .find(|r| r.app_id.eq_ignore_ascii_case(app_id))
            .cloned()
            .unwrap_or(AppRule {
                app_id: app_id.to_string(),
                name: name.to_string(),
                muted: false,
                volume: 1.0,
            });
        f(&mut rule);
        self.config
            .app_rules
            .retain(|r| !r.app_id.eq_ignore_ascii_case(app_id));
        if !rule.is_neutral() {
            self.config.app_rules.push(rule.clone());
        }
        for app in &mut self.apps {
            if app.app_id.eq_ignore_ascii_case(app_id) {
                app.muted = rule.muted;
                app.volume = rule.volume;
            }
        }
        self.schedule_save();
        self.apply_app_rules(false);
        self.dirty_ui = true;
    }

    pub fn refresh_apps(&mut self) {
        if self.preview_mode {
            return;
        }
        self.last_apps_refresh = Instant::now();
        let live = AppSessions::list();
        let mut entries: Vec<AppEntry> = Vec::with_capacity(live.len() + self.config.app_rules.len());
        for a in &live {
            let rule = self
                .config
                .app_rules
                .iter()
                .find(|r| r.app_id.eq_ignore_ascii_case(&a.app_id));
            entries.push(AppEntry {
                app_id: a.app_id.clone(),
                name: a.name.clone(),
                exe_path: a.exe_path.clone(),
                is_playing: a.is_playing,
                is_running: a.is_running,
                muted: rule.map(|r| r.muted).unwrap_or(false),
                volume: rule.map(|r| r.volume).unwrap_or(1.0),
            });
        }
        for rule in &self.config.app_rules {
            if !live.iter().any(|a| a.app_id.eq_ignore_ascii_case(&rule.app_id)) {
                entries.push(AppEntry {
                    app_id: rule.app_id.clone(),
                    name: rule.name.clone(),
                    exe_path: None,
                    is_playing: false,
                    is_running: false,
                    muted: rule.muted,
                    volume: rule.volume,
                });
            }
        }
        self.apps = entries;
        self.dirty_ui = true;
    }

    // --- Event processing & timers ---

    pub fn process_messages(&mut self) -> (bool, bool) {
        let mut request_show = false;
        let mut request_quit = false;
        for msg in self.wake.drain() {
            match msg {
                AppMsg::Engine(ev) => {
                    if ev.run_id == self.engine_run_id {
                        self.on_engine_event(ev);
                    }
                }
                AppMsg::DevicesChanged => {
                    self.devices_due = Some(Instant::now() + Duration::from_millis(300));
                }
                AppMsg::DefaultChanged(_role, id) => {
                    self.on_default_changed(id);
                }
                AppMsg::ContentDetected(gen_id, res) => {
                    self.on_content_detected(gen_id, res);
                }
                AppMsg::SessionCreated => {
                    self.rules_due = Some(Instant::now() + Duration::from_millis(150));
                }
                AppMsg::RulesApplied {
                    sequence,
                    ruled,
                    restore,
                    originals,
                    applied,
                } => {
                    if sequence == self.rules_sequence {
                        self.finish_rules(ruled, restore, originals, applied);
                    }
                }
                AppMsg::RunClosure(f) => f(),
                AppMsg::MediaChanged(info) => self.on_media_changed(info),
                AppMsg::ShowWindow => request_show = true,
                AppMsg::QuitApp => request_quit = true,
            }
        }
        (request_show, request_quit)
    }

    pub fn tick_timers(&mut self, watching_apps: bool) {
        let now = Instant::now();
        if let Some(due) = self.save_due {
            if now >= due {
                self.save_due = None;
                self.save();
            }
        }
        if let Some(due) = self.devices_due {
            if now >= due {
                self.devices_due = None;
                self.devices_changed();
            }
        }
        if let Some(due) = self.rules_due {
            if now >= due {
                self.rules_due = None;
                self.apply_app_rules(false);
                if watching_apps {
                    self.refresh_apps();
                }
            }
        }
        if let Some(due) = self.retry_due {
            if now >= due {
                self.retry_due = None;
                if self.should_run() && !self.engine.is_active() {
                    self.restart_engine(true);
                }
            }
        }
        if let Some(due) = self.wake_due {
            if now >= due {
                self.wake_due = None;
                self.devices_changed();
                if self.should_run() {
                    self.restart_engine(false);
                }
            }
        }
        if self.should_run() && !self.preview_mode && now.saturating_duration_since(self.last_health) >= Duration::from_secs(2) {
            self.last_health = now;
            self.health_check();
        }
        if watching_apps && now.saturating_duration_since(self.last_apps_refresh) >= Duration::from_secs(1) {
            self.refresh_apps();
        }
        if let Some(paused_since) = self.media_paused_since {
            if !self.has_playing_media() && now.saturating_duration_since(paused_since) >= Duration::from_secs(14) {
                self.media_paused_since = None;
                self.mini_dismissed = false;
                self.auto_close_mini_requested = true;
            }
        }
        self.tick_transition(now);
    }

    fn on_media_changed(&mut self, info: Option<MediaInfo>) {
        let was_playing = self.has_playing_media();
        let prev_key = self
            .media
            .as_ref()
            .map(|m| (m.source_id.clone(), m.title.clone(), m.artist.clone()));
        let next_key = info
            .as_ref()
            .map(|m| (m.source_id.clone(), m.title.clone(), m.artist.clone()));
        let track_changed = prev_key != next_key;
        let thumb_changed = self.media.as_ref().map(|m| m.thumbnail.is_some())
            != info.as_ref().map(|m| m.thumbnail.is_some());

        if track_changed || thumb_changed {
            self.media_revision = self.media_revision.wrapping_add(1);
        }
        self.media = info;
        self.dirty_ui = true;

        if self.has_playing_media() {
            self.media_paused_since = None;
            self.auto_close_mini_requested = false;
            if self.config.auto_mini_player && !self.mini_dismissed && (!was_playing || track_changed) {
                self.auto_open_mini_requested = true;
            }
        } else {
            if self.media.is_none() {
                self.mini_dismissed = false;
            }
            self.media_paused_since.get_or_insert_with(Instant::now);
        }
    }

    pub fn on_power_resume(&mut self) {
        self.wake_due = Some(Instant::now() + Duration::from_millis(1500));
    }

    fn tick_transition(&mut self, now: Instant) {
        let Some(ref mut tr_state) = self.transition else {
            return;
        };
        if now.saturating_duration_since(tr_state.last_tick) < Duration::from_millis(32) {
            return;
        }
        tr_state.last_tick = now;
        tr_state.step += 1;
        let t = (tr_state.step as f32 / 36.0).min(1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        for i in 0..BAND_COUNT {
            self.sound.gains[i] =
                tr_state.from_gains[i] + (tr_state.to_gains[i] - tr_state.from_gains[i]) * eased;
        }
        self.sound.preamp =
            tr_state.from_preamp + (tr_state.to_preamp - tr_state.from_preamp) * eased;
        let done = tr_state.step >= 36;
        if done {
            self.transition = None;
        }
        self.on_sound_mutated();
    }

    // --- Internals ---

    fn begin_manual_eq_edit(&mut self) {
        self.transition = None;
        if self.config.auto_preset {
            self.set_auto_preset(false);
        }
        self.sound.preset_id = CUSTOM_ID.to_string();
    }

    fn sound_key(&self) -> String {
        if self.config.per_device_profiles {
            if let Some(ref d) = self.active_device {
                return d.id.clone();
            }
        }
        GLOBAL_SOUND_KEY.to_string()
    }

    fn load_sound(&mut self) {
        self.transition = None;
        let key = self.sound_key();
        self.sound = self.config.sound.get(&key).cloned().unwrap_or_default();
        self.selected_band_id = self.sound.bands.first().map(|b| b.id);
        self.sound_revision += 1;
        self.push_params();
        self.mark_dirty();
    }

    fn on_sound_mutated(&mut self) {
        self.sound_revision += 1;
        self.push_params();
        let key = self.sound_key();
        self.config.sound.insert(key, self.sound.clone());
        self.schedule_save();
        self.mark_dirty();
    }

    fn push_params(&self) {
        self.engine.processor().update(&self.sound, self.bypass);
    }

    fn schedule_save(&mut self) {
        if !self.preview_mode {
            self.save_due = Some(Instant::now() + Duration::from_millis(500));
        }
    }

    fn save(&self) {
        if self.preview_mode {
            return;
        }
        if let Err(e) = SettingsStore::save(&self.config) {
            log::error(format!("Saving settings failed: {e}"));
        }
    }

    fn mark_dirty(&mut self) {
        self.dirty_ui = true;
        self.dirty_tray = true;
    }

    fn set_engine_state(&mut self, next: EngineState) {
        if self.engine_state == next {
            return;
        }
        self.engine_state = next;
        self.reset_detector(false);
        self.mark_dirty();
    }

    fn set_issue(&mut self, next: EngineIssue, detail: Option<String>) {
        if self.issue == next && self.issue_detail == detail {
            return;
        }
        self.issue = next;
        self.issue_detail = detail;
        if next != EngineIssue::None {
            log::info(format!("Issue: {:?} {:?}", next, self.issue_detail));
        }
        self.mark_dirty();
    }

    fn reset_detector(&mut self, release_model: bool) {
        self.auto_policy.reset();
        if self.config.auto_preset && self.is_processing() && !self.preview_mode && !self.shutting_down {
            self.detector.set_paused(self.bypass);
            self.detector_generation = self.detector.start(self.engine.processor());
        } else {
            self.detector.stop(release_model);
        }
    }

    fn on_content_detected(&mut self, gen_id: u64, result: ContentResult) {
        if gen_id != self.detector_generation || !self.config.auto_preset || !self.is_processing() {
            return;
        }
        let Some(kind) = self.auto_policy.next(&result) else {
            return;
        };
        self.detected_content = Some(kind);
        self.dirty_ui = true;
        if self.sound.preset_id != kind.preset_id() {
            if let Some(preset) = Preset::built_ins().iter().find(|p| p.id == kind.preset_id()).cloned() {
                log::info(format!("Auto preset: {} ({})", preset.id, result.summary));
                self.apply_preset(&preset, true);
            }
        }
    }

    fn refresh_devices(&mut self) {
        if self.preview_mode {
            return;
        }
        match AudioDevices::render_devices(false) {
            Ok(list) => self.devices = list,
            Err(e) => {
                log::error(format!("Listing devices failed: {e}"));
                self.devices.clear();
            }
        }
    }

    fn resolve_active_device(&self) -> Option<AudioDevice> {
        let real: Vec<&AudioDevice> = self.real_devices();
        if let Some(ref pref) = self.config.preferred_device_id {
            if let Some(d) = real.iter().find(|d| d.id == *pref) {
                return Some((*d).clone());
            }
        }
        if let Some(cur) = AudioDevices::default_render_device_id(eMultimedia) {
            if let Some(d) = real.iter().find(|d| d.id == cur) {
                return Some((*d).clone());
            }
        }
        if let Some(ref last) = self.config.last_real_default_id {
            if let Some(d) = real.iter().find(|d| d.id == *last) {
                return Some((*d).clone());
            }
        }
        Recovery::best_real_device(&self.devices).cloned()
    }

    pub fn devices_changed(&mut self) {
        if self.shutting_down {
            return;
        }
        self.refresh_devices();
        let next_virtual = AudioDevices::pick_virtual_device(
            &self.devices,
            self.config.virtual_device_id.as_deref(),
        )
        .cloned();
        let next_active = self.resolve_active_device();
        let output_changed = next_active.as_ref().map(|d| &d.id) != self.active_device.as_ref().map(|d| &d.id);
        let virtual_changed = next_virtual.as_ref().map(|d| &d.id) != self.virtual_device.as_ref().map(|d| &d.id);

        if virtual_changed && !self.should_run() {
            self.virtual_device = next_virtual.clone();
        }
        if output_changed {
            log::info(format!(
                "Output device: {} -> {}",
                self.active_device.as_ref().map(|d| d.name.as_str()).unwrap_or("none"),
                next_active.as_ref().map(|d| d.name.as_str()).unwrap_or("none"),
            ));
            self.active_device = next_active;
            self.load_sound();
        }
        let active_ids: HashSet<String> = self
            .devices
            .iter()
            .filter(|d| d.is_active())
            .map(|d| d.id.clone())
            .collect();
        if active_ids != self.watched_device_ids {
            self.restart_session_watcher();
        }
        if output_changed
            || virtual_changed
            || (self.should_run()
                && !self.engine.is_active()
                && matches!(self.issue, EngineIssue::NoVirtualDevice | EngineIssue::NoOutputDevice))
        {
            self.restart_engine(false);
        } else if self.should_run() && self.engine.is_active() {
            self.take_system_default();
        } else if self.changes.owns_default && !(self.should_run() && self.engine.is_active()) {
            self.release_system_default();
        }
        self.mark_dirty();
    }

    fn on_default_changed(&mut self, id: Option<String>) {
        if self.shutting_down {
            return;
        }
        let Some(id) = id else { return };
        let device = self
            .devices
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .or_else(|| AudioDevices::find(&id));
        let Some(dev) = device else {
            self.devices_due = Some(Instant::now() + Duration::from_millis(300));
            return;
        };
        if dev.is_virtual() {
            self.devices_due = Some(Instant::now() + Duration::from_millis(300));
            return;
        }
        self.config.last_real_default_id = Some(id);
        self.schedule_save();
        self.devices_changed();
    }

    pub fn restart_engine(&mut self, is_recovery: bool) {
        if self.shutting_down {
            return;
        }
        if self.preview_mode {
            self.set_engine_state(if self.should_run() {
                EngineState::Standby
            } else {
                EngineState::Off
            });
            self.sample_rate = 48000.0;
            return;
        }
        self.stop_engine();
        if !is_recovery {
            self.recovery_attempts = 0;
        }
        self.set_issue(EngineIssue::None, None);

        if !self.should_run() {
            self.release_system_default();
            self.apply_app_rules(false);
            return;
        }
        self.refresh_devices();
        self.virtual_device = AudioDevices::pick_virtual_device(
            &self.devices,
            self.config.virtual_device_id.as_deref(),
        )
        .cloned();

        let Some(vdev) = self.virtual_device.clone() else {
            self.release_system_default();
            self.set_issue(EngineIssue::NoVirtualDevice, None);
            self.apply_app_rules(false);
            return;
        };
        if let Some(owner) = virtual_device_owner() {
            self.release_system_default();
            self.set_issue(EngineIssue::VirtualDeviceBusy, Some(owner.to_string()));
            self.apply_app_rules(false);
            return;
        }
        let Some(adev) = self.active_device.clone() else {
            self.set_issue(EngineIssue::NoOutputDevice, None);
            self.apply_app_rules(false);
            return;
        };

        self.push_params();
        match self.engine.start(&vdev.id, &adev.id, self.config.latency) {
            Ok(()) => {
                self.engine_run_id = self.engine.run_id();
                self.sample_rate = self.engine.info().map(|i| i.sample_rate as f64).unwrap_or(0.0);
                self.take_system_default();
                let wake_vm = self.wake.clone();
                self.volume_mirror = Some(VolumeMirror::new(
                    &vdev.id,
                    &adev.id,
                    Arc::new(move |f| wake_vm.send(AppMsg::RunClosure(f))),
                ));
                let st = self.engine.state();
                self.set_engine_state(st);
                log::info(format!(
                    "Started: {} -> {}, {:?}",
                    vdev.name,
                    adev.name,
                    self.engine.info()
                ));
            }
            Err(e) => {
                log::error(format!("Start failed on {}: {e}", adev.name));
                self.stop_engine();
                self.release_system_default();
                self.set_issue(EngineIssue::StartFailed, Some(format!("0x{:08X}", e.hresult as u32)));
            }
        }
        self.apply_app_rules(false);
        self.mark_dirty();
    }

    fn stop_engine(&mut self) {
        self.engine_run_id = 0;
        self.engine.stop();
        self.volume_mirror = None;
        self.spectrum.clear();
        self.set_engine_state(EngineState::Off);
    }

    fn on_engine_event(&mut self, ev: EngineEvent) {
        if self.shutting_down {
            return;
        }
        if let Some(err) = ev.error {
            log::error(format!("Engine stopped: {err}"));
            self.stop_engine();
            self.recovery_attempts += 1;
            if self.recovery_attempts <= 3 {
                self.retry_due =
                    Some(Instant::now() + Duration::from_secs(self.recovery_attempts as u64));
            } else {
                self.release_system_default();
                self.set_issue(EngineIssue::ConnectionLost, None);
            }
        } else {
            self.set_engine_state(ev.state);
            if ev.state == EngineState::Running {
                self.recovery_attempts = 0;
            }
        }
    }

    fn take_system_default(&mut self) {
        let (Some(vdev), Some(adev)) = (self.virtual_device.clone(), self.active_device.clone()) else {
            return;
        };
        self.changes.owns_default = true;
        self.changes.virtual_device_id = Some(vdev.id.clone());
        self.changes.restore_device_id = Some(adev.id.clone());
        Recovery::save(&self.changes);
        Recovery::restore_at_sign_in(true);

        let cur = AudioDevices::default_render_device_id(eMultimedia);
        let con = AudioDevices::default_render_device_id(eConsole);
        if cur.as_deref() == Some(vdev.id.as_str()) && con.as_deref() == Some(vdev.id.as_str()) {
            return;
        }
        if let Some(ref c) = cur {
            if self.devices.iter().any(|d| d.id == *c && !d.is_virtual()) {
                self.config.last_real_default_id = Some(c.clone());
            }
        }
        if self.is_default_contested() {
            log::info("Another app keeps changing the default device; pausing");
            self.stop_engine();
            self.release_system_default();
            self.set_issue(EngineIssue::DefaultContested, None);
            return;
        }
        self.ignore_default_until = Instant::now() + Duration::from_secs(2);
        if let Err(e) = DefaultDevice::set(&vdev.id, false) {
            log::error(format!("Could not set the default device: {e}"));
        }
    }

    fn is_default_contested(&mut self) -> bool {
        let now = Instant::now();
        while let Some(&front) = self.default_retakes.front() {
            if now.saturating_duration_since(front) > Duration::from_secs(30) {
                self.default_retakes.pop_front();
            } else {
                break;
            }
        }
        self.default_retakes.push_back(now);
        self.default_retakes.len() > 6
    }

    fn release_system_default(&mut self) {
        if !self.changes.owns_default {
            return;
        }
        self.ignore_default_until = Instant::now() + Duration::from_secs(2);
        let pref = self.active_device.as_ref().map(|d| d.id.as_str());
        if Recovery::release_default(&mut self.changes, pref) {
            Recovery::restore_at_sign_in(false);
            self.release_pending = false;
        } else if !self.release_pending {
            self.release_pending = true;
            log::info("Default device not given back yet (no real device available); will retry");
        }
        Recovery::save(&self.changes);
    }

    fn health_check(&mut self) {
        if !self.should_run() || self.shutting_down {
            return;
        }
        if self.changes.owns_default && !self.engine.is_active() {
            self.release_system_default();
        }
        if matches!(self.issue, EngineIssue::VirtualDeviceBusy | EngineIssue::NoVirtualDevice) {
            self.refresh_devices();
            let candidate = AudioDevices::pick_virtual_device(
                &self.devices,
                self.config.virtual_device_id.as_deref(),
            );
            if candidate.is_some() && virtual_device_owner().is_none() {
                self.restart_engine(false);
            }
            return;
        }
        if !self.engine.is_active() {
            return;
        }
        let Some(ref vdev) = self.virtual_device else {
            return;
        };
        if let Some(owner) = virtual_device_owner() {
            self.stop_engine();
            self.release_system_default();
            self.set_issue(EngineIssue::VirtualDeviceBusy, Some(owner.to_string()));
            return;
        }
        if Instant::now() > self.ignore_default_until {
            if let Some(cur) = AudioDevices::default_render_device_id(eMultimedia) {
                if cur != vdev.id {
                    self.on_default_changed(Some(cur));
                }
            }
        }
    }

    fn apply_app_rules(&mut self, releasing: bool) {
        if self.preview_mode || (self.shutting_down && !releasing) {
            return;
        }
        let active = self.should_run() && !releasing;
        let mut ruled: HashSet<String> = HashSet::new();
        let mut targets: HashMap<String, (bool, f32)> = HashMap::new();
        if active {
            for r in &self.config.app_rules {
                ruled.insert(r.app_id.to_ascii_lowercase());
                targets.insert(r.app_id.clone(), (r.muted, r.volume));
            }
        }
        let restore: Vec<String> = self
            .changes
            .touched_apps
            .iter()
            .filter(|a| !ruled.contains(&a.to_ascii_lowercase()))
            .cloned()
            .collect();
        for app in &restore {
            targets
                .entry(app.clone())
                .or_insert_with(|| self.changes.original_of(app));
        }

        let mut touched: HashSet<String> = ruled.clone();
        for a in &restore {
            touched.insert(a.to_ascii_lowercase());
        }
        self.changes.touched_apps = touched.into_iter().collect();
        Recovery::save(&self.changes);
        if targets.is_empty() {
            return;
        }

        self.rules_sequence += 1;
        let seq = self.rules_sequence;
        let originals = self.changes.original_apps.clone();
        if releasing {
            let mut orig_mut = originals;
            let applied = AppSessions::apply(&targets, Some(&mut orig_mut));
            self.finish_rules(ruled, restore, orig_mut, applied);
        } else if let Some(ref tx) = self.rules_tx {
            let _ = tx.send(RulesJob {
                sequence: seq,
                targets,
                ruled,
                restore,
                originals,
            });
        }
    }

    fn finish_rules(
        &mut self,
        ruled: HashSet<String>,
        restore: Vec<String>,
        originals: HashMap<String, AppVolume>,
        applied: HashSet<String>,
    ) {
        for (app, orig) in originals {
            if !self
                .changes
                .original_apps
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&app))
            {
                self.changes.original_apps.insert(app, orig);
            }
        }
        for app in &restore {
            if applied.contains(&app.to_ascii_lowercase()) {
                self.changes
                    .original_apps
                    .retain(|k, _| !k.eq_ignore_ascii_case(app));
            }
        }
        let mut next_touched: HashSet<String> = ruled;
        for app in restore {
            if !applied.contains(&app.to_ascii_lowercase()) {
                next_touched.insert(app.to_ascii_lowercase());
            }
        }
        self.changes.touched_apps = next_touched.into_iter().collect();
        Recovery::save(&self.changes);
    }

    fn restart_session_watcher(&mut self) {
        if self.preview_mode || self.shutting_down {
            return;
        }
        self.watched_device_ids = self
            .devices
            .iter()
            .filter(|d| d.is_active())
            .map(|d| d.id.clone())
            .collect();
        if let Some(ref tx) = self.watcher_tx {
            let _ = tx.send(WatcherCmd::Restart);
        }
    }

    pub fn shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        self.transition = None;
        self.detector.dispose();
        self.save();
        self.stop_engine();
        self.release_system_default();
        self.apply_app_rules(true);
        self.device_monitor = None;
        self.media_watcher = None;
        if let Some(tx) = self.watcher_tx.take() {
            let _ = tx.send(WatcherCmd::Stop);
        }
        self.rules_tx = None;
        log::info("Shut down");
    }
}

fn virtual_device_owner() -> Option<&'static str> {
    if is_process_running("FxSound.exe") {
        Some("FxSound")
    } else {
        None
    }
}

pub fn snap(value: f32, step: f32, min: f32, max: f32) -> f32 {
    let v = ((value / step).round() * step).clamp(min, max);
    if v == 0.0 { 0.0 } else { v }
}

pub fn format_db(v: f32) -> String {
    let v = if v.abs() < 0.05 { 0.0 } else { v };
    format!("{:+.1} dB", v)
}

pub fn format_signed(v: f32) -> String {
    let v = if v.abs() < 0.05 { 0.0 } else { v };
    format!("{:+.1}", v)
}

pub fn format_percent(v: f32) -> String {
    format!("{:.0}%", (v * 100.0).round())
}

pub fn format_freq_short(f: f64) -> String {
    if f >= 1000.0 {
        format!("{}k", (f / 1000.0) as i32)
    } else {
        format!("{}", f as i32)
    }
}

pub fn format_hertz(f: f64) -> String {
    if f >= 1000.0 {
        if f >= 10000.0 {
            format!("{:.1} kHz", f / 1000.0)
        } else {
            format!("{:.2} kHz", f / 1000.0)
        }
    } else {
        format!("{:.0} Hz", f.round())
    }
}

pub fn device_kind_label(dev: Option<&AudioDevice>) -> &'static str {
    match dev.map(|d| d.transport) {
        None => "—",
        Some(DeviceTransport::Bluetooth) => "Bluetooth",
        Some(DeviceTransport::BuiltIn) => tr("Loa / jack tích hợp", "Built-in"),
        Some(DeviceTransport::Usb) => "USB",
        Some(DeviceTransport::Hdmi) => "HDMI / DP",
        Some(DeviceTransport::Spdif) => "S/PDIF",
        Some(DeviceTransport::Virtual) => tr("Thiết bị ảo", "Virtual"),
        Some(DeviceTransport::Other) => tr("Khác", "Other"),
    }
}

pub fn preset_palette(preset_id: &str) -> [Color; 3] {
    match preset_id {
        "rock" | "metal" => [
            Color::rgb(249, 115, 22),
            Color::rgb(225, 29, 72),
            Color::rgb(147, 51, 234),
        ],
        "edm" | "dance" | "bass" | "hiphop" => [
            Color::rgb(6, 182, 212),
            Color::rgb(99, 102, 241),
            Color::rgb(236, 72, 153),
        ],
        "vpop" | "pop" | "kpop" => [
            Color::rgb(56, 189, 248),
            Color::rgb(129, 140, 248),
            Color::rgb(244, 114, 182),
        ],
        "bolero" | "acoustic" | "jazz" | "rnb" | "vocal" => [
            Color::rgb(245, 158, 11),
            Color::rgb(217, 119, 6),
            Color::rgb(190, 24, 93),
        ],
        "lofi" | "chill" | "night" | "classical" => [
            Color::rgb(20, 184, 166),
            Color::rgb(99, 102, 241),
            Color::rgb(139, 92, 246),
        ],
        "gaming" | "movie" => [
            Color::rgb(14, 165, 233),
            Color::rgb(79, 70, 229),
            Color::rgb(168, 85, 247),
        ],
        _ => [Color::BRAND_CYAN, Color::BRAND_INDIGO, Color::BRAND_PURPLE],
    }
}

/// Synthesizes a smooth anti-aliased 128x128 32-bit BMP album cover for crisp HiDPI preview screenshots.
fn make_preview_album_bmp() -> Vec<u8> {
    const W: usize = 128;
    const H: usize = 128;
    let pixel_bytes = W * H * 4;
    let file_size = 54 + pixel_bytes;
    let mut out = Vec::with_capacity(file_size);

    // BITMAPFILEHEADER (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes), top-down 32bpp BGRA
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&(-(H as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for y in 0..H {
        let ny = y as f32 / (H - 1) as f32;
        for x in 0..W {
            let nx = x as f32 / (W - 1) as f32;

            // Dreamy deep indigo -> electric cyan -> aurora magenta sky
            let mut r = 16.0 + nx * 155.0 + ny * 88.0;
            let mut g = 28.0 + (1.0 - nx) * 165.0 * (1.0 - ny * 0.55) + (1.0 - ny) * 32.0;
            let mut b = 128.0 + (1.0 - ny) * 118.0 + nx * 36.0;

            // Smooth sweeping aurora ribbon across upper sky
            let rib_y = 0.24 + 0.08 * (nx * 4.5).sin() + 0.04 * (nx * 9.0).cos();
            let rib = (-((ny - rib_y) * 9.0).powi(2)).exp();
            r += 50.0 * rib * nx;
            g += 135.0 * rib * (1.0 - nx * 0.45);
            b += 120.0 * rib;

            // Silky anti-aliased glowing sun / moon orb
            let dx = nx - 0.50;
            let dy = ny - 0.44;
            let dist = dx.hypot(dy);
            let sun_r = 0.235;
            // Smooth 2px anti-aliased edge
            let sun_cov = ((sun_r - dist) * 62.0 + 0.5).clamp(0.0, 1.0);
            if sun_cov > 0.0 {
                let grad = ((0.64 - ny) / 0.42).clamp(0.0, 1.0);
                let sr = 255.0;
                let sg = 92.0 + grad * 148.0;
                let sb = 148.0 + grad * 68.0;
                // Subtle soft horizontal horizon mist slits in lower third of orb
                let cut_zone = ((ny - 0.50) / 0.16).clamp(0.0, 1.0);
                let band = ((ny * 36.0).sin() * 0.5 + 0.5).powf(2.0);
                let alpha = sun_cov * (1.0 - cut_zone * 0.55 * band);
                r = r * (1.0 - alpha) + sr * alpha;
                g = g * (1.0 - alpha) + sg * alpha;
                b = b * (1.0 - alpha) + sb * alpha;
            }
            // Smooth outer atmospheric bloom around orb
            let halo = (1.0 - ((dist - sun_r * 0.85).max(0.0) / 0.42).clamp(0.0, 1.0)).powf(2.4) * 0.48;
            r += 245.0 * halo;
            g += 92.0 * halo;
            b += 168.0 * halo;

            // Silky twilight ocean reflection below horizon (ny > 0.65)
            let sea = ((ny - 0.65) * 48.0).clamp(0.0, 1.0);
            if sea > 0.0 {
                let d = ((ny - 0.65) / 0.35).clamp(0.0, 1.0);
                let ripple = (1.0 - ((nx - 0.5).abs() / (0.28 - d * 0.08).max(0.04)).clamp(0.0, 1.0)).powf(1.8);
                let wave = ((ny * 52.0 + (nx * 14.0).sin() * 0.8).sin() * 0.5 + 0.5).powf(2.4);
                let gleam = ripple * wave * (1.0 - d * 0.45);
                let wr = r * 0.38 + 255.0 * gleam * 0.72 + 40.0 * (1.0 - d);
                let wg = g * 0.34 + 135.0 * gleam * 0.65 + 18.0 * (1.0 - d);
                let wb = b * 0.58 + 210.0 * gleam * 0.68 + 62.0 * (1.0 - d);
                r = r * (1.0 - sea) + wr * sea;
                g = g * (1.0 - sea) + wg * sea;
                b = b * (1.0 - sea) + wb * sea;
            }

            // Subtle vignette for studio album cover depth
            let vig = (1.0 - ((nx - 0.5).hypot(ny - 0.5) * 0.55).powi(2)).clamp(0.72, 1.0);
            out.push((b * vig).clamp(0.0, 255.0) as u8);
            out.push((g * vig).clamp(0.0, 255.0) as u8);
            out.push((r * vig).clamp(0.0, 255.0) as u8);
            out.push(255u8);
        }
    }
    out
}
