//! Which processes use audio, and which app the user knows them as.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_foundation::NSString;
use objc2_core_audio::{
    kAudioHardwarePropertyProcessObjectList, kAudioProcessPropertyBundleID, kAudioProcessPropertyPID,
};

use crate::audio::hal::{self, GLOBAL, ObjectId, SYSTEM};

/// A user-facing app, as shown on the Apps page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerApp {
    pub bundle_id: String,
    pub name: String,
    /// Path of the .app bundle, for its icon.
    pub path: Option<String>,
}

/// A process known to the audio system, attributed to the app that owns it when there is one
/// (e.g. "Google Chrome Helper" belongs to Google Chrome; system daemons have no owner).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProcess {
    pub id: ObjectId,
    pub pid: i32,
    pub bundle_id: String,
    pub owner: Option<OwnerApp>,
}

/// Reads the process list and remembers each process's owner, which never changes for a given audio object.
#[derive(Default)]
pub struct ProcessTable {
    cache: HashMap<ObjectId, AudioProcess>,
}

impl ProcessTable {
    /// Every audio process except NavTune itself. Call from the main thread.
    pub fn refresh(&mut self) -> Vec<AudioProcess> {
        let ids = live_process_ids();
        let me = std::process::id() as i32;
        let mut apps: Option<RunningApps> = None;
        let mut result = Vec::with_capacity(ids.len());
        for &id in &ids {
            if let Some(known) = self.cache.get(&id).filter(|p| p.owner.is_some()) {
                result.push(known.clone());
                continue;
            }
            let pid: i32 = hal::read(id, kAudioProcessPropertyPID, GLOBAL).unwrap_or(0);
            let bundle_id = hal::read_string(id, kAudioProcessPropertyBundleID).unwrap_or_default();
            let owner = apps.get_or_insert_with(RunningApps::current).owner(pid, &bundle_id);
            let process = AudioProcess { id, pid, bundle_id, owner };
            self.cache.insert(id, process.clone());
            result.push(process);
        }
        let alive: HashSet<ObjectId> = ids.into_iter().collect();
        self.cache.retain(|id, _| alive.contains(id));
        result.retain(|p| p.pid != me);
        result
    }
}

/// NavTune's own audio object, if macOS already knows one.
pub fn own_process() -> Option<ObjectId> {
    hal::process_object(std::process::id() as i32)
}

pub fn live_process_ids() -> Vec<ObjectId> {
    hal::read_ids(SYSTEM, kAudioHardwarePropertyProcessObjectList, GLOBAL)
}

/// Where an installed app lives, whether or not it is running.
pub fn app_path(bundle_id: &str) -> Option<String> {
    let url = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))?;
    url.path().map(|p| p.to_string())
}

pub fn is_app_running(bundle_id: &str) -> bool {
    !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle_id)).is_empty()
}

/// Regular (Dock) apps running now.
struct RunningApps {
    by_pid: HashMap<i32, OwnerApp>,
}

impl RunningApps {
    fn current() -> Self {
        let by_pid = NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
            .filter_map(|app| Some((app.processIdentifier(), owner_app(&app)?)))
            .collect();
        Self { by_pid }
    }

    fn owner(&self, pid: i32, bundle_id: &str) -> Option<OwnerApp> {
        // The process itself or one of its ancestors (browser helpers).
        let mut current = Some(pid);
        for _ in 0..6 {
            let Some(p) = current else { break };
            if let Some(app) = self.by_pid.get(&p) {
                return Some(app.clone());
            }
            current = parent_pid(p);
        }
        // XPC services are children of launchd; macOS knows which app each one works for.
        // Web views play through com.apple.WebKit.GPU, one per app, so this tells Safari from other apps.
        if let Some(app) = responsible_pid(pid).and_then(|p| self.by_pid.get(&p)) {
            return Some(app.clone());
        }
        if bundle_id.is_empty() {
            return None;
        }
        self.by_pid
            .values()
            .find(|app| bundle_id.strip_prefix(&app.bundle_id).is_some_and(|rest| rest.starts_with('.')))
            .cloned()
    }
}

fn owner_app(app: &Retained<NSRunningApplication>) -> Option<OwnerApp> {
    let bundle_id = app.bundleIdentifier()?.to_string();
    let path = app.bundleURL().and_then(|url| url.path()).map(|p| p.to_string());
    let name = app.localizedName().map(|n| n.to_string()).unwrap_or_else(|| bundle_id.clone());
    Some(OwnerApp { bundle_id, name, path })
}

/// `proc_bsdshortinfo` from <sys/proc_info.h>; unlike the full record it is readable for every user's processes.
#[repr(C)]
#[derive(Default)]
struct ShortBsdInfo {
    pid: u32,
    parent: u32,
    group: u32,
    status: u32,
    command: [u8; 16],
    flags: u32,
    ids: [u32; 6],
    reserved: u32,
}

const PROC_PIDT_SHORTBSDINFO: i32 = 13;

fn parent_pid(pid: i32) -> Option<i32> {
    let mut info = ShortBsdInfo::default();
    let size = size_of::<ShortBsdInfo>() as i32;
    // SAFETY: the kernel writes at most `size` bytes into a record of exactly that size.
    let written =
        unsafe { libc::proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast::<c_void>(), size) };
    (written == size && info.parent > 1).then_some(info.parent as i32)
}

/// The app macOS holds responsible for a process (the one named in privacy prompts).
/// Not in the public headers, so it is looked up at run time and simply skipped if it ever disappears.
fn responsible_pid(pid: i32) -> Option<i32> {
    type Lookup = unsafe extern "C" fn(i32) -> i32;
    static LOOKUP: OnceLock<Option<Lookup>> = OnceLock::new();
    let lookup = LOOKUP.get_or_init(|| {
        // SAFETY: the symbol, when present, has the signature `pid_t (pid_t)`.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr());
            (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, Lookup>(symbol))
        }
    });
    let responsible = lookup.map(|f| unsafe { f(pid) })?;
    (responsible > 1 && responsible != pid).then_some(responsible)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(bundle_id: &str) -> OwnerApp {
        OwnerApp { bundle_id: bundle_id.into(), name: bundle_id.into(), path: None }
    }

    #[test]
    fn helper_bundle_ids_belong_to_their_app() {
        let apps = RunningApps { by_pid: HashMap::from([(500_001, app("com.spotify.client"))]) };
        let owner = |bundle_id: &str| apps.owner(0, bundle_id).map(|o| o.bundle_id);
        assert_eq!(owner("com.spotify.client.helper").as_deref(), Some("com.spotify.client"));
        // A longer id that merely starts with the same letters is a different app.
        assert_eq!(owner("com.spotify.clientx"), None);
        assert_eq!(owner(""), None);
    }

    #[test]
    fn parent_of_this_process_is_known() {
        assert_eq!(parent_pid(std::process::id() as i32), Some(std::os::unix::process::parent_id() as i32));
    }
}
