//! Receives everything macOS tells the app and passes it to the shell.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSMenuItem, NSMenuItemValidation, NSWindow, NSWindowDelegate};
use objc2_foundation::{NSNotification, NSString};

use super::menus::Command;
use super::shell::Shell;

pub struct DelegateIvars {
    /// Show made-up data and touch neither audio nor files.
    pub preview: bool,
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and `Delegate` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the signatures match the protocol.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            Shell::start(self);
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _app: &NSApplication) -> bool {
            false
        }

        /// NavTune was opened again from Finder or the Dock while it runs in the menu bar.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, _has_windows: bool) -> bool {
            with_shell(Shell::show_main_window);
            false
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _notification: &NSNotification) {
            // The login item may have been changed in System Settings.
            with_shell(Shell::refresh_login_item);
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn supports_secure_restorable_state(&self, _app: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            with_shell(Shell::shut_down);
        }
    }

    // SAFETY: the signatures match the protocol.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            // Only the main window has a close button.
            with_shell(Shell::main_window_closes);
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, notification: &NSNotification) {
            with_window(notification, Shell::window_lost_keyboard);
        }

        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, notification: &NSNotification) {
            with_window(notification, Shell::window_moved);
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion_state(&self, notification: &NSNotification) {
            with_window(notification, Shell::window_uncovered);
        }
    }

    // SAFETY: the signature matches the protocol.
    unsafe impl NSMenuItemValidation for Delegate {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            Shell::get().is_some_and(|shell| shell.validate(item))
        }
    }

    // SAFETY: all of these are only sent with the argument they expect.
    impl Delegate {
        #[unsafe(method(runCommand:))]
        fn run_command(&self, item: &NSMenuItem) {
            if let Some(command) = Command::of(item) {
                with_shell(|shell| shell.run(command));
            }
        }

        #[unsafe(method(applyPreset:))]
        fn apply_preset(&self, item: &NSMenuItem) {
            if let Some(id) = item.representedObject().and_then(|id| id.downcast::<NSString>().ok()) {
                with_shell(|shell| shell.update(|state| state.apply_preset_by_id(&id.to_string())));
            }
        }

        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: Option<&AnyObject>) {
            with_shell(Shell::status_item_clicked);
        }

        #[unsafe(method(timerFired:))]
        fn timer_fired(&self, _timer: Option<&AnyObject>) {
            with_shell(Shell::timer_fired);
        }

        #[unsafe(method(systemWoke:))]
        fn system_woke(&self, _notification: &NSNotification) {
            with_shell(|shell| shell.update(|state| state.system_woke()));
        }

        #[unsafe(method(appLaunched:))]
        fn app_launched(&self, _notification: &NSNotification) {
            with_shell(|shell| shell.update(|state| state.processes_changed()));
        }
    }
);

impl Delegate {
    pub fn new(preview: bool, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { preview });
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

fn with_shell(act: impl FnOnce(&Shell)) {
    if let Some(shell) = Shell::get() {
        act(&shell);
    }
}

fn with_window(notification: &NSNotification, act: impl FnOnce(&Shell, &NSWindow)) {
    if let Some(window) = notification.object().and_then(|window| window.downcast::<NSWindow>().ok()) {
        with_shell(|shell| act(shell, &window));
    }
}
