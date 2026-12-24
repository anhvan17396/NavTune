//! Holds the state, the windows and the menu bar icon, and keeps them in step.
//!
//! AppKit may call back into this code from almost any of its functions, so none of them is called
//! while the state is borrowed.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, MainThreadBound};
use navtune_core::audio::MediaCommand;
use navtune_core::model::{L10n, tr};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventType, NSFloatingWindowLevel, NSImage, NSMenuItem, NSPopUpMenuWindowLevel, NSScreen, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWindowTitleVisibility, NSWorkspace, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidWakeNotification,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSDate, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer, NSUserDefaults, ns_string,
};

use super::delegate::Delegate;
use super::live_video::{Candidate, LiveVideo};
use super::menus::{self, Command, on_or_off};
use super::surface::{Panel, Screen, SurfaceView};
use super::{dialogs, system};
use crate::gfx::Gpu;
use crate::log;
use crate::state::{AppState, VideoIssue, WakeChannel};
use crate::ui::UiAction;
use crate::ui::flyout::{FLYOUT_WIDTH, draw_flyout, flyout_height};
use crate::ui::mini_player::{MAX_MINI_SIZE, draw_mini_player, min_mini_size, mini_size};
use crate::ui::pages::{HEADER_HEIGHT, MIN_WINDOW_SIZE, PageId, WINDOW_SIZE, draw_main_window};
use crate::ui::theme::{Theme, ThemeStyle};
use crate::ui::widgets::Ui;

const WEBSITE: &str = "https://navtools.vn";
const PRIVACY_SETTINGS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
const SOUND_SETTINGS: &str = "x-apple.systempreferences:com.apple.Sound-Settings.extension";
/// Distance of the mini player from the edges of the screen.
const MINI_MARGIN: f64 = 18.0;
const MIN_MARGIN: f64 = 8.0;
/// A click on the menu bar icon first closes the panel by taking the keyboard from it, and must not open it again.
const REOPEN_DELAY: Duration = Duration::from_millis(300);

mod key {
    pub const SPACE: u16 = 49;
    pub const ESCAPE: u16 = 53;
}

/// A window and the view in it.
#[derive(Clone)]
struct Host {
    window: Retained<NSWindow>,
    surface: Retained<SurfaceView>,
}

/// What windows and menus were last told.
#[derive(Clone, Copy, Default)]
struct Applied {
    style: Option<ThemeStyle>,
    is_vietnamese: Option<bool>,
    in_dock: Option<bool>,
    icon_is_on: Option<bool>,
    mini_size: (f32, f32),
    deadline: Option<Instant>,
}

pub struct Shell {
    mtm: MainThreadMarker,
    delegate: Retained<Delegate>,
    pub state: RefCell<AppState>,
    /// Exists while a window is open.
    gpu: RefCell<Option<Gpu>>,
    page: Cell<PageId>,
    main: RefCell<Option<Host>>,
    flyout: RefCell<Option<Host>>,
    mini: RefCell<Option<Host>>,
    /// The mini player came by itself, so it may leave by itself.
    is_mini_automatic: Cell<bool>,
    /// Exists while the mini player shows live video.
    video: RefCell<Option<LiveVideo>>,
    flyout_closed: Cell<Option<Instant>>,
    status_item: Retained<NSStatusItem>,
    timer: Retained<NSTimer>,
    applied: Cell<Applied>,
    is_settling: Cell<bool>,
}

thread_local! {
    static SHELL: OnceCell<Rc<Shell>> = const { OnceCell::new() };
}

/// Runs `work` soon, after the current event is done with.
fn later(work: impl FnOnce() + 'static, mtm: MainThreadMarker) {
    let work = MainThreadBound::new(work, mtm);
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            work.into_inner(mtm)();
        }
    });
}

impl Shell {
    pub fn get() -> Option<Rc<Self>> {
        SHELL.with(|shell| shell.get().cloned())
    }

    pub fn start(delegate: &Delegate) {
        let mtm = delegate.mtm();
        let preview = delegate.ivars().preview;
        let wake = WakeChannel::new(|| {
            DispatchQueue::main().exec_async(|| {
                if let Some(shell) = Self::get() {
                    shell.process_messages();
                }
            });
        });
        let state = AppState::new(wake, preview);

        let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: the delegate lives as long as the app and has methods for these selectors.
        let timer = unsafe {
            if let Some(button) = status_item.button(mtm) {
                button.setTarget(Some(delegate));
                button.setAction(Some(sel!(statusItemClicked:)));
                button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);
            }
            for (selector, name) in [
                (sel!(systemWoke:), NSWorkspaceDidWakeNotification),
                (sel!(appLaunched:), NSWorkspaceDidLaunchApplicationNotification),
            ] {
                workspace.addObserver_selector_name_object(delegate, selector, Some(name), None);
            }
            // Never fires on its own; `schedule_timer` tells it when to.
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                1e9,
                delegate,
                sel!(timerFired:),
                None,
                true,
            )
        };
        // SAFETY: this is the main thread, and the mode is a constant string of Foundation.
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };

        let shell = Rc::new(Self {
            mtm,
            delegate: delegate.retain(),
            state: RefCell::new(state),
            gpu: RefCell::new(None),
            page: Cell::new(PageId::Equalizer),
            main: RefCell::new(None),
            flyout: RefCell::new(None),
            mini: RefCell::new(None),
            is_mini_automatic: Cell::new(false),
            video: RefCell::new(None),
            flyout_closed: Cell::new(None),
            status_item,
            timer,
            applied: Cell::default(),
            is_settling: Cell::new(false),
        });
        SHELL.with(|cell| {
            let _ = cell.set(shell.clone());
        });
        shell.settle();
        let is_new = shell.state.borrow().is_welcome_visible();
        if is_new || preview {
            shell.show_main_window();
        }
    }

    pub fn shut_down(&self) {
        self.state.borrow_mut().shutdown();
        NSStatusBar::systemStatusBar().removeStatusItem(&self.status_item);
    }

    fn app(&self) -> Retained<NSApplication> {
        NSApplication::sharedApplication(self.mtm)
    }

    // MARK: - Keeping everything in step

    /// Changes the state and updates everything that shows it.
    pub fn update(&self, change: impl FnOnce(&mut AppState)) {
        change(&mut self.state.borrow_mut());
        self.settle();
    }

    fn process_messages(&self) {
        self.update(AppState::process_messages);
    }

    pub fn timer_fired(&self) {
        self.change_applied(|applied| applied.deadline = None);
        self.update(|state| state.tick(Instant::now()));
    }

    /// Brings windows, menus and the timer in line with the state.
    pub fn settle(&self) {
        // Changing a window can lead back here.
        if self.is_settling.replace(true) {
            return;
        }
        self.follow_mini_requests();
        self.follow_video();
        self.fit_windows();
        self.apply_look();
        self.update_status_item();
        if std::mem::take(&mut self.state.borrow_mut().needs_redraw) {
            for host in self.hosts() {
                host.surface.request_frames(1);
            }
        }
        self.schedule_timer();
        self.is_settling.set(false);
    }

    fn change_applied(&self, change: impl FnOnce(&mut Applied)) {
        let mut applied = self.applied.get();
        change(&mut applied);
        self.applied.set(applied);
    }

    fn schedule_timer(&self) {
        let video = self.video.borrow().as_ref().and_then(LiveVideo::next_look);
        let deadline = self.state.borrow().next_deadline().into_iter().chain(video).min();
        if deadline == self.applied.get().deadline {
            return;
        }
        self.change_applied(|applied| applied.deadline = deadline);
        match deadline {
            None => self.timer.setFireDate(&NSDate::distantFuture()),
            Some(deadline) => {
                let delay = deadline.saturating_duration_since(Instant::now()).as_secs_f64();
                self.timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(delay));
                // Lets macOS bundle wakeups.
                self.timer.setTolerance((delay * 0.1).min(0.25));
            }
        }
    }

    fn apply_look(&self) {
        let (style, in_dock) = {
            let state = self.state.borrow();
            (state.theme_style(), state.config.show_in_dock)
        };
        let applied = self.applied.get();
        if applied.style != Some(style) {
            self.change_applied(|applied| applied.style = Some(style));
            for host in self.hosts() {
                dress(&host.window, style);
                host.surface.request_frames(1);
            }
        }
        if applied.in_dock != Some(in_dock) {
            self.change_applied(|applied| applied.in_dock = Some(in_dock));
            let policy = match in_dock {
                true => NSApplicationActivationPolicy::Regular,
                false => NSApplicationActivationPolicy::Accessory,
            };
            self.app().setActivationPolicy(policy);
            // Leaving the Dock sends the app to the back.
            if let Some(host) = self.host(Screen::Main) {
                self.app().activate();
                host.window.makeKeyAndOrderFront(None);
            }
        }
        let is_vietnamese = L10n::is_vietnamese();
        if applied.is_vietnamese != Some(is_vietnamese) {
            self.change_applied(|applied| applied.is_vietnamese = Some(is_vietnamese));
            let (menu, windows) = menus::main_menu(&self.delegate);
            self.app().setMainMenu(Some(&menu));
            self.app().setWindowsMenu(Some(&windows));
        }
    }

    fn update_status_item(&self) {
        let (is_on, tooltip) = {
            let mut state = self.state.borrow_mut();
            if !std::mem::take(&mut state.needs_menu_update) {
                return;
            }
            (state.is_on(), format!("NavTune: {} · {}", state.status_text(), state.current_preset_name()))
        };
        let Some(button) = self.status_item.button(self.mtm) else { return };
        button.setToolTip(Some(&NSString::from_str(&tooltip)));
        if self.applied.get().icon_is_on != Some(is_on) {
            self.change_applied(|applied| applied.icon_is_on = Some(is_on));
            let symbol = if is_on { ns_string!("slider.vertical.3") } else { ns_string!("speaker.slash") };
            let image =
                NSImage::imageWithSystemSymbolName_accessibilityDescription(symbol, Some(ns_string!("NavTune")));
            button.setImage(image.as_deref());
        }
    }

    // MARK: - Drawing

    pub fn with_gpu<T>(&self, draw: impl FnOnce(&mut Gpu) -> Option<T>) -> Option<T> {
        self.gpu.borrow_mut().as_mut().and_then(draw)
    }

    pub fn theme(&self) -> Theme {
        let style = self.state.borrow().theme_style();
        // SAFETY: constant strings of AppKit.
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let best = self
            .app()
            .effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
        Theme::for_style(style, best.is_some_and(|name| &*name == dark))
    }

    pub fn draw_screen(&self, screen: Screen, ui: &mut Ui) -> Option<UiAction> {
        let mut state = self.state.borrow_mut();
        match screen {
            Screen::Main => {
                let mut page = self.page.get();
                let action = draw_main_window(ui, &mut state, &mut page);
                self.page.set(page);
                action
            }
            Screen::Flyout => draw_flyout(ui, &mut state),
            Screen::Mini => draw_mini_player(ui, &mut state),
        }
    }

    // MARK: - Windows

    fn slot(&self, screen: Screen) -> &RefCell<Option<Host>> {
        match screen {
            Screen::Main => &self.main,
            Screen::Flyout => &self.flyout,
            Screen::Mini => &self.mini,
        }
    }

    fn host(&self, screen: Screen) -> Option<Host> {
        self.slot(screen).borrow().clone()
    }

    fn hosts(&self) -> impl Iterator<Item = Host> {
        [Screen::Main, Screen::Flyout, Screen::Mini].into_iter().filter_map(|screen| self.host(screen))
    }

    fn is_window_of(&self, window: &NSWindow, screen: Screen) -> bool {
        self.host(screen).is_some_and(|host| std::ptr::eq(&*host.window, window))
    }

    /// Puts a view into a new window. Returns `None` if this Mac can't draw it.
    fn install(&self, screen: Screen, window: Retained<NSWindow>, radius: f64) -> Option<Host> {
        if self.gpu.borrow().is_none() {
            match Gpu::new() {
                Ok(gpu) => *self.gpu.borrow_mut() = Some(gpu),
                Err(error) => {
                    log::error(format!("No window can be drawn: {error}"));
                    dialogs::show_error(
                        tr("NavTune không vẽ được cửa sổ", "NavTune can't draw its window"),
                        &error,
                        self.mtm,
                    );
                    return None;
                }
            }
        }
        let size = window.contentRectForFrameRect(window.frame()).size;
        let surface = SurfaceView::new(screen, size, radius, self.mtm);
        self.with_gpu(|gpu| {
            surface.use_device(gpu.device());
            Some(())
        });
        // SAFETY: `Host` owns the window, so closing must not release it.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setContentView(Some(&surface));
        window.makeFirstResponder(Some(&surface));
        window.setDelegate(Some(ProtocolObject::from_ref(&*self.delegate)));
        dress(&window, self.state.borrow().theme_style());
        let host = Host { window, surface };
        *self.slot(screen).borrow_mut() = Some(host.clone());
        self.windows_changed();
        Some(host)
    }

    fn remove(&self, screen: Screen) {
        let Some(host) = self.slot(screen).borrow_mut().take() else { return };
        host.surface.stop();
        host.window.setDelegate(None);
        host.window.orderOut(None);
        // One of the window's own methods may be running.
        later(move || drop(host), self.mtm);
        self.windows_changed();
    }

    fn windows_changed(&self) {
        let is_any_open = self.hosts().next().is_some();
        self.state.borrow_mut().set_windows_visible(is_any_open);
        if !is_any_open {
            later(
                || {
                    if let Some(shell) = Self::get()
                        && shell.hosts().next().is_none()
                    {
                        *shell.gpu.borrow_mut() = None;
                    }
                },
                self.mtm,
            );
        }
        self.settle();
    }

    pub fn show_main_window(&self) {
        self.close_flyout();
        let host = match self.host(Screen::Main) {
            Some(host) => host,
            None => {
                let Some(host) = self.make_main_window() else { return };
                host
            }
        };
        self.refresh_login_item();
        self.app().activate();
        host.window.makeKeyAndOrderFront(None);
        host.surface.request_frames(1);
    }

    fn make_main_window(&self) -> Option<Host> {
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let frame = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: to_cg(WINDOW_SIZE) };
        // SAFETY: `install` keeps the window from releasing itself.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(self.mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(ns_string!("NavTune"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setContentMinSize(to_cg(MIN_WINDOW_SIZE));
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        let host = self.install(Screen::Main, window, 0.0)?;
        let name = ns_string!("NavTuneMain");
        if !host.window.setFrameUsingName(name) {
            host.window.center();
        }
        host.window.setFrameAutosaveName(name);
        Some(host)
    }

    pub fn main_window_closes(&self) {
        self.state.borrow_mut().welcome_requested = false;
        self.remove(Screen::Main);
    }

    /// Panels float above other windows and leave the app in front alone.
    fn make_panel(&self, screen: Screen, frame: CGRect, radius: f64) -> Option<Host> {
        let mut style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        if screen == Screen::Mini {
            style |= NSWindowStyleMask::Resizable;
        }
        let panel = Panel::new(screen, frame, style, self.mtm);
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::UtilityWindow);
        let (level, behavior) = match screen {
            Screen::Flyout => (NSPopUpMenuWindowLevel, NSWindowCollectionBehavior::Transient),
            _ => (NSFloatingWindowLevel, NSWindowCollectionBehavior::Stationary),
        };
        panel.setLevel(level);
        panel.setCollectionBehavior(
            behavior
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        self.install(screen, Retained::into_super(Retained::into_super(panel)), radius)
    }

    pub fn window_lost_keyboard(&self, window: &NSWindow) {
        if self.is_window_of(window, Screen::Flyout) {
            self.close_flyout();
        }
    }

    pub fn window_moved(&self, window: &NSWindow) {
        if self.is_window_of(window, Screen::Mini) {
            let origin = window.frame().origin;
            self.state.borrow_mut().set_mini_position(origin.x.round() as i32, origin.y.round() as i32);
            self.settle();
        }
    }

    /// The window is no longer hidden behind others, or it is now.
    pub fn window_uncovered(&self, window: &NSWindow) {
        if let Some(host) = self.hosts().find(|host| std::ptr::eq(&*host.window, window)) {
            host.surface.request_frames(1);
        }
    }

    /// Resizes panels whose content needs another size.
    fn fit_windows(&self) {
        let (flyout_height, mini) = {
            let state = self.state.borrow();
            (flyout_height(&state) as f64, (mini_size(&state), min_mini_size(&state)))
        };
        if let Some(host) = self.host(Screen::Flyout) {
            let mut frame = host.window.frame();
            if (frame.size.height - flyout_height).abs() > 0.5 {
                frame.origin.y += frame.size.height - flyout_height;
                frame.size.height = flyout_height;
                host.window.setFrame_display(frame, true);
                host.window.invalidateShadow();
            }
        }
        let (size, min_size) = mini;
        if let Some(host) = self.host(Screen::Mini)
            && self.applied.get().mini_size != size
        {
            self.change_applied(|applied| applied.mini_size = size);
            // Usually sits in the bottom right corner of the screen, so that is the corner that stays.
            let old = host.window.frame();
            let size = to_cg(size);
            let origin = CGPoint { x: old.origin.x + old.size.width - size.width, y: old.origin.y };
            host.window.setContentMinSize(to_cg(min_size));
            host.window.setFrame_display(self.on_screen(CGRect { origin, size }), true);
            host.window.invalidateShadow();
        }
    }

    /// Moves `frame` so that all of it is visible on the screen it is mostly on.
    fn on_screen(&self, frame: CGRect) -> CGRect {
        let (x, y) = (frame.origin.x + frame.size.width * 0.5, frame.origin.y + frame.size.height * 0.5);
        let distance = |screen: &NSScreen| {
            let area = screen.frame();
            let beyond = |v: f64, start: f64, length: f64| (start - v).max(v - start - length).max(0.0);
            beyond(x, area.origin.x, area.size.width) + beyond(y, area.origin.y, area.size.height)
        };
        let screens = NSScreen::screens(self.mtm);
        let Some(screen) = screens.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))) else { return frame };
        let area = screen.visibleFrame();
        let fit = |v: f64, length: f64, start: f64, room: f64| {
            v.min(start + room - length - MIN_MARGIN).max(start + MIN_MARGIN)
        };
        let origin = CGPoint {
            x: fit(frame.origin.x, frame.size.width, area.origin.x, area.size.width),
            y: fit(frame.origin.y, frame.size.height, area.origin.y, area.size.height),
        };
        CGRect { origin, size: frame.size }
    }

    // MARK: - Menu bar icon

    pub fn status_item_clicked(&self) {
        let event = self.app().currentEvent();
        let is_secondary = event.is_some_and(|event| {
            event.r#type() == NSEventType::RightMouseDown
                || event.modifierFlags().contains(NSEventModifierFlags::Control)
        });
        if !is_secondary {
            return self.toggle_flyout();
        }
        self.close_flyout();
        let menu = menus::status_menu(&self.delegate, &self.state.borrow());
        // With a menu set, macOS opens it in the right place and highlights the icon.
        self.status_item.setMenu(Some(&menu));
        if let Some(button) = self.status_item.button(self.mtm) {
            // SAFETY: the sender may be nil.
            unsafe { button.performClick(None) };
        }
        self.status_item.setMenu(None);
    }

    fn toggle_flyout(&self) {
        if self.host(Screen::Flyout).is_some() {
            return self.close_flyout();
        }
        if self.flyout_closed.get().is_some_and(|closed| closed.elapsed() < REOPEN_DELAY) {
            return;
        }
        let size = to_cg((FLYOUT_WIDTH, flyout_height(&self.state.borrow())));
        let button = self.status_item.button(self.mtm);
        let icon = button.as_ref().and_then(|button| {
            let window = button.window()?;
            Some(window.convertRectToScreen(button.convertRect_toView(button.bounds(), None)))
        });
        let (center, bottom) = icon.map_or_else(
            || {
                let pointer = NSEvent::mouseLocation();
                (pointer.x, pointer.y - 12.0)
            },
            |icon| (icon.origin.x + icon.size.width * 0.5, icon.origin.y),
        );
        let origin = CGPoint { x: center - size.width * 0.5, y: bottom - size.height - 6.0 };
        let frame = CGRect { origin, size };
        let Some(host) = self.make_panel(Screen::Flyout, self.on_screen(frame), 12.0) else { return };
        host.window.orderFrontRegardless();
        host.window.makeKeyWindow();
        if let Some(button) = button {
            button.highlight(true);
        }
    }

    fn close_flyout(&self) {
        if self.host(Screen::Flyout).is_none() {
            return;
        }
        self.flyout_closed.set(Some(Instant::now()));
        self.remove(Screen::Flyout);
        if let Some(button) = self.status_item.button(self.mtm) {
            button.highlight(false);
        }
    }

    // MARK: - Mini player

    fn follow_mini_requests(&self) {
        let (open, close) = {
            let mut state = self.state.borrow_mut();
            let open = std::mem::take(&mut state.open_mini_requested) && state.config.has_onboarded;
            (open, std::mem::take(&mut state.close_mini_requested))
        };
        if open && self.host(Screen::Mini).is_none() {
            self.open_mini(true);
        } else if close && self.is_mini_automatic.get() {
            self.close_mini(false);
        }
    }

    fn toggle_mini(&self) {
        self.close_flyout();
        if self.host(Screen::Mini).is_some() { self.close_mini(true) } else { self.open_mini(false) }
    }

    fn open_mini(&self, is_automatic: bool) {
        self.is_mini_automatic.set(is_automatic);
        let (size, min_size, place) = {
            let mut state = self.state.borrow_mut();
            if !is_automatic {
                state.mini_dismissed = false;
            }
            let place = state.config.mini_pos_x.zip(state.config.mini_pos_y);
            (mini_size(&state), min_mini_size(&state), place)
        };
        self.change_applied(|applied| applied.mini_size = size);
        let size = to_cg(size);
        let origin = match place {
            Some((x, y)) => CGPoint { x: x as f64, y: y as f64 },
            None => {
                let area = NSScreen::mainScreen(self.mtm).map_or(CGRect::ZERO, |screen| screen.visibleFrame());
                let x = area.origin.x + area.size.width - size.width - MINI_MARGIN;
                CGPoint { x, y: area.origin.y + MINI_MARGIN }
            }
        };
        let frame = self.on_screen(CGRect { origin, size });
        let Some(host) = self.make_panel(Screen::Mini, frame, 16.0) else { return };
        host.window.setContentMinSize(to_cg(min_size));
        host.window.setContentMaxSize(to_cg(MAX_MINI_SIZE));
        host.window.orderFrontRegardless();
    }

    /// `is_dismissed` keeps it from coming back by itself during this song.
    fn close_mini(&self, is_dismissed: bool) {
        self.state.borrow_mut().mini_dismissed |= is_dismissed;
        self.remove(Screen::Mini);
    }

    // MARK: - Live video

    /// Runs the live video while the mini player wants to show it.
    fn follow_video(&self) {
        let (is_wanted, crop) = {
            let state = self.state.borrow();
            (state.mini_video_mode && !state.preview && self.host(Screen::Mini).is_some(), state.mini_video_crop)
        };
        let is_running = self.video.borrow().is_some();
        if is_wanted != is_running {
            // Asks for a permission, so nothing may be borrowed.
            let video = is_wanted.then(LiveVideo::new);
            self.video.replace(video);
        }
        let mut video = self.video.borrow_mut();
        let (issue, area, has_picture) = match video.as_mut() {
            Some(video) => {
                video.look();
                (video.issue(), video.area(crop), video.has_picture())
            }
            None if is_running => (None, [0.0, 0.0, 1.0, 1.0], false),
            None => return,
        };
        if !has_picture {
            self.with_gpu(|gpu| {
                gpu.set_video(None);
                Some(())
            });
        }
        let mut state = self.state.borrow_mut();
        if (state.mini_video_issue, state.mini_video_area) != (issue, area) {
            (state.mini_video_issue, state.mini_video_area) = (issue, area);
            state.needs_redraw = true;
        }
    }

    pub fn video_windows_listed(&self, answer: Result<Vec<Candidate>, VideoIssue>) {
        if let Some(video) = self.video.borrow_mut().as_mut() {
            video.choose(answer, self.state.borrow().media.as_ref());
        }
        self.settle();
    }

    pub fn video_frame_arrived(&self) {
        if let Some(frame) = self.video.borrow_mut().as_mut().and_then(LiveVideo::take_frame) {
            self.with_gpu(|gpu| {
                gpu.set_video(frame.surface().as_deref());
                Some(())
            });
        }
        self.settle();
        if let Some(host) = self.host(Screen::Mini) {
            host.surface.request_frames(1);
        }
    }

    /// `is_by_user`: with the button that macOS shows in the menu bar while a window is captured.
    pub fn video_stopped(&self, window_id: u32, is_by_user: bool, reason: &str) {
        if let Some(video) = self.video.borrow_mut().as_mut() {
            video.stopped(window_id, reason);
        }
        self.update(|state| {
            if is_by_user && state.mini_video_mode {
                state.toggle_mini_video();
            }
        });
    }

    // MARK: - What the user asks for

    /// A press where there is no control.
    pub fn background_pressed(&self, screen: Screen, event: &NSEvent) {
        let Some(host) = self.host(screen) else { return };
        let from_top = host.surface.bounds().size.height - event.locationInWindow().y;
        match screen {
            Screen::Main if from_top > HEADER_HEIGHT as f64 => {}
            Screen::Main if event.clickCount() == 2 => title_bar_double_clicked(&host.window),
            Screen::Main | Screen::Mini => host.window.performWindowDragWithEvent(event),
            Screen::Flyout => {}
        }
    }

    /// Returns false for keys that mean nothing here.
    pub fn key_pressed(&self, screen: Screen, event: &NSEvent) -> bool {
        let (is_new, is_guide_open, has_media) = {
            let state = self.state.borrow();
            (!state.config.has_onboarded, state.is_welcome_visible(), state.media.is_some())
        };
        match event.keyCode() {
            key::ESCAPE if screen == Screen::Flyout => self.close_flyout(),
            key::ESCAPE if is_guide_open && !is_new => self.update(|state| {
                state.welcome_requested = false;
                state.needs_redraw = true;
            }),
            key::SPACE if has_media && !is_guide_open && !event.isARepeat() => self.run(Command::PlayPause),
            _ => return false,
        }
        true
    }

    /// Sets the check mark of a menu item. Returns whether it can be clicked.
    pub fn validate(&self, item: &NSMenuItem) -> bool {
        // Dialogs wait for an answer.
        if self.app().modalWindow().is_some() {
            return false;
        }
        let state = self.state.borrow();
        let is_on = state.is_on();
        let (is_checked, is_enabled) = match Command::of(item) {
            // A preset, checked when its menu was made.
            None => return is_on,
            Some(Command::OpenWindow | Command::OpenSettings) => (false, true),
            Some(Command::ToggleMini) => (self.host(Screen::Mini).is_some(), true),
            Some(Command::ToggleOn) => (is_on, true),
            Some(Command::ToggleOriginal) => (state.bypass, is_on),
            Some(Command::ToggleAutoPreset) => (state.config.auto_preset, is_on),
            Some(Command::PlayPause | Command::PreviousTrack | Command::NextTrack) => (false, state.media.is_some()),
        };
        drop(state);
        item.setState(on_or_off(is_checked));
        is_enabled
    }

    pub fn run(&self, command: Command) {
        match command {
            Command::OpenWindow => self.show_main_window(),
            Command::OpenSettings => {
                self.page.set(PageId::Settings);
                self.show_main_window();
            }
            Command::ToggleMini => self.toggle_mini(),
            Command::ToggleOn => self.update(|state| state.set_is_on(!state.is_on())),
            Command::ToggleOriginal => self.update(|state| state.set_bypass(!state.bypass)),
            Command::ToggleAutoPreset => self.update(|state| state.set_auto_preset(!state.config.auto_preset)),
            Command::PlayPause => self.update(|state| state.media_command(MediaCommand::TogglePlayPause)),
            Command::PreviousTrack => self.update(|state| state.media_command(MediaCommand::Previous)),
            Command::NextTrack => self.update(|state| state.media_command(MediaCommand::Next)),
        }
    }

    pub fn perform(&self, action: UiAction) {
        let mtm = self.mtm;
        match action {
            UiAction::SavePreset => {
                let title = tr("Lưu preset", "Save preset");
                let text = tr("Đặt tên cho đường EQ hiện tại:", "Name for the current EQ curve:");
                if let Some(name) = dialogs::ask_name(title, text, "", mtm) {
                    self.update(|state| state.save_as_preset(&name));
                }
            }
            UiAction::RenamePreset { id, name } => {
                let title = tr("Đổi tên preset", "Rename preset");
                let text = tr("Nhập tên mới cho preset:", "Enter a new preset name:");
                if let Some(name) = dialogs::ask_name(title, text, &name, mtm) {
                    self.update(|state| state.rename_preset(&id, &name));
                }
            }
            UiAction::ImportPresets => {
                if let Some(path) = dialogs::pick_presets_file(mtm) {
                    self.update(|state| state.import_presets(&path));
                }
            }
            UiAction::ExportPresets => {
                if let Some(path) = dialogs::pick_place_for_presets(mtm) {
                    self.update(|state| state.export_presets(&path));
                }
            }
            UiAction::ConfirmSoundReset => {
                let title = tr("Khôi phục cài đặt âm thanh?", "Reset sound settings?");
                let text = tr(
                    "EQ và hiệu ứng của mọi thiết bị sẽ về mặc định. Preset của anh vẫn được giữ.",
                    "EQ and effects for every device go back to default. Your presets are kept.",
                );
                if dialogs::confirm(title, text, tr("Khôi phục", "Reset"), mtm) {
                    self.update(|state| state.reset_all_sound());
                }
            }
            UiAction::ToggleLaunchAtLogin => self.toggle_launch_at_login(),
            UiAction::OpenPrivacySettings => system::open(PRIVACY_SETTINGS),
            UiAction::OpenSoundSettings => system::open(SOUND_SETTINGS),
            UiAction::OpenLogFolder => system::open_folder(&log::folder()),
            UiAction::OpenWebsite => system::open(WEBSITE),
            UiAction::OpenMainWindow => self.show_main_window(),
            UiAction::ToggleMiniPlayer => self.toggle_mini(),
            UiAction::CloseMiniPlayer => self.close_mini(true),
            UiAction::Quit => self.app().terminate(None),
        }
    }

    fn toggle_launch_at_login(&self) {
        let wanted = !self.state.borrow().launches_at_login;
        if let Err(error) = system::set_launch_at_login(wanted) {
            log::error(format!("Changing the login item failed: {error}"));
            let title =
                tr("Không thay đổi được chế độ khởi động cùng máy", "Couldn't change launch at login");
            dialogs::show_error(title, &error, self.mtm);
        }
        self.refresh_login_item();
    }

    pub fn refresh_login_item(&self) {
        if self.host(Screen::Main).is_none() {
            return;
        }
        let is_on = !self.state.borrow().preview && system::launches_at_login();
        self.update(|state| {
            state.needs_redraw |= state.launches_at_login != is_on;
            state.launches_at_login = is_on;
        });
    }
}

/// What a double click on a title bar does is up to the user.
fn title_bar_double_clicked(window: &NSWindow) {
    let wish = NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleActionOnDoubleClick"));
    match wish.map(|wish| wish.to_string()).as_deref() {
        Some("Minimize") => window.performMiniaturize(None),
        Some("None") => {}
        _ => window.performZoom(None),
    }
}

fn to_cg((width, height): (f32, f32)) -> CGSize {
    CGSize { width: width as f64, height: height as f64 }
}

/// Gives the parts of a window that macOS draws the same look as the rest.
fn dress(window: &NSWindow, style: ThemeStyle) {
    // SAFETY: constant strings of AppKit.
    let name = unsafe {
        match style {
            ThemeStyle::Auto => None,
            ThemeStyle::Light => Some(NSAppearanceNameAqua),
            ThemeStyle::Dark | ThemeStyle::Neon | ThemeStyle::Minimal => Some(NSAppearanceNameDarkAqua),
        }
    };
    window.setAppearance(name.and_then(NSAppearance::appearanceNamed).as_deref());
}
