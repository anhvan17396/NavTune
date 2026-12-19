use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows::core::{implement, Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::{
    eRender, AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionManager2, IAudioSessionNotification,
    IAudioSessionNotification_Impl, IMMDevice, ISimpleAudioVolume, DEVICE_STATE_ACTIVE,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::audio::com_audio::to_wide;
use crate::audio::devices::AudioDevices;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioApp {
    pub app_id: String,
    pub name: String,
    pub exe_path: Option<String>,
    pub is_playing: bool,
    pub is_running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppVolume {
    pub muted: bool,
    pub volume: f32,
}

struct SessionInfo {
    app_id: String,
    name: String,
    path: Option<String>,
    is_active: bool,
}

type CacheEntry = (String, String, Option<String>);

fn process_cache() -> &'static Mutex<HashMap<u32, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct AppSessions;

impl AppSessions {
    pub fn list() -> Vec<AudioApp> {
        let mut apps: HashMap<String, AudioApp> = HashMap::new();
        for s in Self::enumerate(&mut |_, _| {}) {
            let key = s.app_id.to_ascii_lowercase();
            apps.entry(key)
                .and_modify(|existing| {
                    if s.is_active {
                        existing.is_playing = true;
                    }
                })
                .or_insert(AudioApp {
                    app_id: s.app_id,
                    name: s.name,
                    exe_path: s.path,
                    is_playing: s.is_active,
                    is_running: true,
                });
        }
        let mut list: Vec<AudioApp> = apps.into_values().collect();
        list.sort_by(|a, b| {
            b.is_playing
                .cmp(&a.is_playing)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        list
    }

    pub fn apply(
        apps: &HashMap<String, (bool, f32)>,
        mut originals: Option<&mut HashMap<String, AppVolume>>,
    ) -> HashSet<String> {
        let mut applied = HashSet::new();
        if apps.is_empty() {
            return applied;
        }
        let lower_targets: HashMap<String, (bool, f32)> = apps
            .iter()
            .map(|(k, &v)| (k.to_ascii_lowercase(), v))
            .collect();

        Self::enumerate(&mut |session, volume| {
            let key = session.app_id.to_ascii_lowercase();
            let Some(&(target_muted, target_vol)) = lower_targets.get(&key) else {
                return;
            };
            unsafe {
                let Ok(muted) = volume.GetMute() else { return };
                let Ok(level) = volume.GetMasterVolume() else { return };
                if let Some(ref mut orig) = originals {
                    if !orig.keys().any(|k| k.eq_ignore_ascii_case(&session.app_id)) {
                        orig.insert(
                            session.app_id.clone(),
                            AppVolume {
                                muted: muted.as_bool(),
                                volume: level,
                            },
                        );
                    }
                }
                let mut ok = true;
                if muted.as_bool() != target_muted {
                    ok &= volume.SetMute(target_muted, &GUID::zeroed()).is_ok();
                }
                if (level - target_vol).abs() > 0.001 {
                    ok &= volume
                        .SetMasterVolume(target_vol.clamp(0.0, 1.0), &GUID::zeroed())
                        .is_ok();
                }
                if ok {
                    applied.insert(session.app_id.to_ascii_lowercase());
                }
            }
        });
        applied
    }

    fn enumerate<F: FnMut(&SessionInfo, &ISimpleAudioVolume)>(visit: &mut F) -> Vec<SessionInfo> {
        let mut result = Vec::new();
        let Ok(enumerator) = AudioDevices::create_enumerator() else {
            return result;
        };
        let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else {
            return result;
        };
        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        let mut seen_pids = HashSet::new();
        let own_pid = std::process::id();

        for i in 0..count {
            if let Ok(device) = unsafe { collection.Item(i) } {
                Self::visit_device(&device, own_pid, &mut result, &mut seen_pids, visit);
            }
        }

        if let Ok(mut cache) = process_cache().lock() {
            cache.retain(|pid, _| seen_pids.contains(pid));
        }
        result
    }

    fn visit_device<F: FnMut(&SessionInfo, &ISimpleAudioVolume)>(
        device: &IMMDevice,
        own_pid: u32,
        result: &mut Vec<SessionInfo>,
        seen_pids: &mut HashSet<u32>,
        visit: &mut F,
    ) {
        let Ok(manager) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else {
            return;
        };
        let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
            return;
        };
        let count = unsafe { sessions.GetCount() }.unwrap_or(0);
        for s in 0..count {
            let Ok(ctrl) = (unsafe { sessions.GetSession(s) }) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            unsafe {
                if ctrl2.IsSystemSoundsSession() == S_OK {
                    continue;
                }
                let Ok(state) = ctrl2.GetState() else {
                    continue;
                };
                if state == AudioSessionStateExpired {
                    continue;
                }
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if pid == 0 || pid == own_pid {
                    continue;
                }
                seen_pids.insert(pid);
                let (app_id, name, path) = Self::describe_pid(pid);
                if app_id.is_empty() {
                    continue;
                }
                let info = SessionInfo {
                    app_id,
                    name,
                    path,
                    is_active: state == AudioSessionStateActive,
                };
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    visit(&info, &vol);
                }
                result.push(info);
            }
        }
    }

    pub fn describe_pid(pid: u32) -> (String, String, Option<String>) {
        if let Ok(cache) = process_cache().lock() {
            if let Some(entry) = cache.get(&pid) {
                return entry.clone();
            }
        }
        let path = query_process_path(pid);
        let (app_id, name) = if let Some(ref p) = path {
            let file_name = Path::new(p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let friendly = friendly_name(p).unwrap_or_else(|| {
                Path::new(p)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&file_name)
                    .to_string()
            });
            (file_name, friendly)
        } else {
            (String::new(), String::new())
        };
        let entry = (app_id, name, path);
        if let Ok(mut cache) = process_cache().lock() {
            cache.insert(pid, entry.clone());
        }
        entry
    }
}

fn query_process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        if ok && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}

fn friendly_name(path: &str) -> Option<String> {
    unsafe {
        let wide = to_wide(path);
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(PCWSTR(wide.as_ptr()), Some(0), size, data.as_mut_ptr() as *mut _).is_err() {
            return None;
        }
        // Read translation table
        let trans_query = to_wide("\\VarFileInfo\\Translation");
        let mut trans_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut trans_len = 0u32;
        let (lang, cp) = if VerQueryValueW(
            data.as_ptr() as *const _,
            PCWSTR(trans_query.as_ptr()),
            &mut trans_ptr,
            &mut trans_len,
        )
        .as_bool()
            && trans_len >= 4
            && !trans_ptr.is_null()
        {
            let pair = std::slice::from_raw_parts(trans_ptr as *const u16, 2);
            (pair[0], pair[1])
        } else {
            (0x0409u16, 0x04B0u16)
        };

        let query_field = |field: &str| -> Option<String> {
            let sub = to_wide(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{field}"));
            let mut val_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut val_len = 0u32;
            if VerQueryValueW(
                data.as_ptr() as *const _,
                PCWSTR(sub.as_ptr()),
                &mut val_ptr,
                &mut val_len,
            )
            .as_bool()
                && !val_ptr.is_null()
                && val_len > 1
            {
                let slice = std::slice::from_raw_parts(val_ptr as *const u16, val_len as usize);
                let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                let s = String::from_utf16_lossy(&slice[..end]).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            None
        };

        if let Some(desc) = query_field("FileDescription") {
            if desc.len() <= 48 {
                return Some(desc);
            }
        }
        query_field("ProductName")
    }
}

#[implement(IAudioSessionNotification)]
struct SessionNotif {
    on_created: Arc<dyn Fn() + Send + Sync>,
}

impl IAudioSessionNotification_Impl for SessionNotif_Impl {
    fn OnSessionCreated(&self, _newsession: windows::core::Ref<'_, IAudioSessionControl>) -> windows::core::Result<()> {
        (self.on_created)();
        Ok(())
    }
}

pub struct SessionWatcher {
    managers: Vec<IAudioSessionManager2>,
    notif: IAudioSessionNotification,
}

impl SessionWatcher {
    pub fn new(on_created: Arc<dyn Fn() + Send + Sync>) -> Self {
        let notif: IAudioSessionNotification = SessionNotif { on_created }.into();
        let mut managers = Vec::new();
        if let Ok(enumerator) = AudioDevices::create_enumerator() {
            if let Ok(collection) = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) } {
                let count = unsafe { collection.GetCount() }.unwrap_or(0);
                for i in 0..count {
                    if let Ok(device) = unsafe { collection.Item(i) } {
                        if let Ok(mgr) = unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) } {
                            // Windows only notifies clients that have enumerated sessions once.
                            let _ = unsafe { mgr.GetSessionEnumerator() };
                            if unsafe { mgr.RegisterSessionNotification(&notif) }.is_ok() {
                                managers.push(mgr);
                            }
                        }
                    }
                }
            }
        }
        Self { managers, notif }
    }
}

impl Drop for SessionWatcher {
    fn drop(&mut self) {
        for mgr in &self.managers {
            unsafe {
                let _ = mgr.UnregisterSessionNotification(&self.notif);
            }
        }
    }
}
