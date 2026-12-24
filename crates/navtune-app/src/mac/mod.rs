//! Everything that talks to AppKit: windows, the menu bar icon, menus and dialogs.

mod delegate;
mod dialogs;
mod live_video;
mod menus;
mod shell;
mod surface;
mod system;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

use delegate::Delegate;

/// Runs until the user quits. `preview` shows made-up data and touches neither audio nor files.
pub fn run(preview: bool) {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    if !preview && !system::become_the_only_copy() {
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::new(preview, mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
