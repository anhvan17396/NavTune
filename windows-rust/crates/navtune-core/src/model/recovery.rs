use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{eConsole, eMultimedia};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{
    OpenMutexW, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};

use crate::audio::app_sessions::{AppSessions, AppVolume};
use crate::audio::com_audio::to_wide;
use crate::audio::devices::{AudioDevice, AudioDevices, DefaultDevice, DeviceTransport};
use crate::model::settings::SettingsStore;

pub const INSTANCE_MUTEX_NAME: &str = "Local\\NavTune.Instance";
const RUN_ONCE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
const RUN_ONCE_VALUE: &str = "NavTuneRestoreAudio";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemChanges {
    #[serde(default)]
    pub owns_default: bool,
    #[serde(default)]
    pub virtual_device_id: Option<String>,
    #[serde(default)]
    pub restore_device_id: Option<String>,
    #[serde(default)]
    pub touched_apps: Vec<String>,
    #[serde(default)]
    pub original_apps: HashMap<String, AppVolume>,
}

impl SystemChanges {
    pub fn is_empty(&self) -> bool {
        !self.owns_default && self.touched_apps.is_empty()
    }

    pub fn original_of(&self, app_id: &str) -> (bool, f32) {
        self.original_apps
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(app_id))
            .map(|(_, v)| (v.muted, v.volume))
            .unwrap_or((false, 1.0))
    }
}

pub struct Recovery;

impl Recovery {
    pub fn state_path() -> PathBuf {
        SettingsStore::folder().join("system-changes.json")
    }

    pub fn load() -> SystemChanges {
        let path = Self::state_path();
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<SystemChanges>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(changes: &SystemChanges) {
        if let Ok(json) = serde_json::to_string_pretty(changes) {
            let _ = SettingsStore::write_atomically(&Self::state_path(), &json);
        }
    }

    pub fn release_default(changes: &mut SystemChanges, preferred_target: Option<&str>) -> bool {
        if !changes.owns_default {
            return true;
        }
        let Some(ref virtual_id) = changes.virtual_device_id else {
            changes.owns_default = false;
            return true;
        };

        let on_virtual = || {
            AudioDevices::default_render_device_id(eConsole).as_deref() == Some(virtual_id.as_str())
                || AudioDevices::default_render_device_id(eMultimedia).as_deref()
                    == Some(virtual_id.as_str())
        };

        if on_virtual() {
            let Ok(all) = AudioDevices::render_devices(false) else {
                return false;
            };
            let real: Vec<&AudioDevice> = all
                .iter()
                .filter(|d| d.is_active() && !d.is_virtual())
                .collect();
            let target = preferred_target
                .and_then(|p| real.iter().find(|d| d.id == p).map(|d| d.id.as_str()))
                .or_else(|| {
                    changes
                        .restore_device_id
                        .as_deref()
                        .and_then(|r| real.iter().find(|d| d.id == r).map(|d| d.id.as_str()))
                })
                .or_else(|| Self::best_real_device(&all).map(|d| d.id.as_str()));
            let Some(target_id) = target else {
                return false;
            };
            if DefaultDevice::set(target_id, false).is_err() {
                return false;
            }
            if on_virtual() {
                return false;
            }
        }

        changes.owns_default = false;
        true
    }

    pub fn undo(changes: &mut SystemChanges) {
        Self::release_default(changes, None);
        if !changes.touched_apps.is_empty() {
            let mut unique: Vec<String> = Vec::new();
            for app in &changes.touched_apps {
                if !unique.iter().any(|u| u.eq_ignore_ascii_case(app)) {
                    unique.push(app.clone());
                }
            }
            let targets: HashMap<String, (bool, f32)> = unique
                .iter()
                .map(|a| (a.clone(), changes.original_of(a)))
                .collect();
            let restored = AppSessions::apply(&targets, None);
            changes.touched_apps = unique
                .into_iter()
                .filter(|a| !restored.contains(&a.to_ascii_lowercase()))
                .collect();
            changes
                .original_apps
                .retain(|k, _| !restored.contains(&k.to_ascii_lowercase()));
        }
        if !changes.owns_default {
            Self::restore_at_sign_in(false);
        }
        Self::save(changes);
    }

    pub fn restore_at_sign_in(enabled: bool) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let is_navtune = exe
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("NavTune.exe"))
            .unwrap_or(false);
        if !is_navtune {
            return;
        }
        unsafe {
            let subkey = to_wide(RUN_ONCE_KEY);
            let value_name = to_wide(RUN_ONCE_VALUE);
            let mut hkey = HKEY::default();
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
            .is_ok()
            {
                if enabled {
                    let cmd = format!("\"{}\" --restore-audio", exe.display());
                    let wide = to_wide(&cmd);
                    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                    let _ = RegSetValueExW(hkey, PCWSTR(value_name.as_ptr()), Some(0), REG_SZ, Some(bytes));
                } else {
                    let _ = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }

    pub fn best_real_device(devices: &[AudioDevice]) -> Option<&AudioDevice> {
        devices
            .iter()
            .filter(|d| d.is_active() && !d.is_virtual())
            .min_by(|a, b| {
                let rank = |t: DeviceTransport| match t {
                    DeviceTransport::Bluetooth => 0,
                    DeviceTransport::Usb => 1,
                    DeviceTransport::BuiltIn => 2,
                    DeviceTransport::Other => 3,
                    DeviceTransport::Hdmi => 4,
                    _ => 5,
                };
                rank(a.transport)
                    .cmp(&rank(b.transport))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            })
    }

    pub fn is_navtune_running() -> bool {
        let name = to_wide(INSTANCE_MUTEX_NAME);
        unsafe {
            match OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x00100000), false, PCWSTR(name.as_ptr())) {
                Ok(h) => {
                    let _ = CloseHandle(h);
                    true
                }
                Err(_) => false,
            }
        }
    }

    /// Ultra-lightweight watchdog (~1.5-2.5 MB RAM): waits on the parent PID without loading COM/UI.
    /// Only touches COM if NavTune actually left system changes behind after an unexpected death.
    pub fn run_watchdog(parent_pid: u32) -> i32 {
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) {
                let _ = WaitForSingleObject(handle, INFINITE);
                let _ = CloseHandle(handle);
            }
        }
        thread::sleep(Duration::from_millis(400));
        for _ in 0..600 {
            if Self::is_navtune_running() {
                return 0;
            }
            let mut changes = Self::load();
            if changes.is_empty() {
                return 0;
            }
            Self::undo(&mut changes);
            if !changes.owns_default {
                return 0;
            }
            thread::sleep(Duration::from_secs(3));
        }
        0
    }
}
