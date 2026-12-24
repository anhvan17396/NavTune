//! Small favors from macOS.

use std::path::Path;
use std::time::{Duration, Instant};

use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::log;

pub fn launches_at_login() -> bool {
    // SAFETY: the main app service always exists.
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

pub fn set_launch_at_login(on: bool) -> Result<(), String> {
    // SAFETY: the main app service always exists.
    let result = unsafe {
        let service = SMAppService::mainAppService();
        if on { service.registerAndReturnError() } else { service.unregisterAndReturnError() }
    };
    result.map_err(|error| error.localizedDescription().to_string())
}

/// Opens a web page or a page of System Settings.
pub fn open(address: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(address)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

pub fn open_folder(folder: &Path) {
    let _ = std::fs::create_dir_all(folder);
    if let Some(folder) = folder.to_str() {
        NSWorkspace::sharedWorkspace().openURL(&NSURL::fileURLWithPath(&NSString::from_str(folder)));
    }
}

/// Two copies of NavTune would process each other's sound. If this very copy is running already, shows it and
/// returns false. Another copy, such as an older version somewhere else, is asked to quit.
pub fn become_the_only_copy() -> bool {
    let bundle = NSBundle::mainBundle();
    let Some(id) = bundle.bundleIdentifier() else { return true };
    let own_pid = std::process::id() as i32;
    let here = bundle.bundleURL();
    for other in NSRunningApplication::runningApplicationsWithBundleIdentifier(&id) {
        let pid = other.processIdentifier();
        if pid == own_pid {
            continue;
        }
        if other.bundleURL().is_some_and(|url| url.path() == here.path()) {
            NSWorkspace::sharedWorkspace().openURL(&here);
            return false;
        }
        log::info("Asking another copy of NavTune to quit");
        other.terminate();
        let deadline = Instant::now() + Duration::from_secs(5);
        // SAFETY: signal 0 only asks whether the process exists.
        while unsafe { libc::kill(pid, 0) } == 0 {
            if Instant::now() > deadline {
                log::error("The other copy of NavTune is still running");
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    true
}
