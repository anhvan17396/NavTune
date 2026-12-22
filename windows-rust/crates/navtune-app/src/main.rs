#![windows_subsystem = "windows"]

mod autostart;
mod dwm_mirror;
mod log;
mod state;
mod tray;
mod ui;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use navtune_core::audio::com_audio::to_wide;
use navtune_core::model::recovery::INSTANCE_MUTEX_NAME;
use navtune_core::model::{tr, Recovery, SettingsStore};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForMultipleObjects, CREATE_NO_WINDOW,
    EVENT_MODIFY_STATE, INFINITE,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, KillTimer, LoadCursorW, LoadIconW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenuEx, TranslateMessage, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, MF_CHECKED, MF_STRING, MINMAXINFO, MSG, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_ENDSESSION, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDOWN,
    WM_PAINT, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};

use crate::autostart::{
    confirm_dialog, is_system_dark_theme, open_json_dialog, prompt_text_dialog, save_json_dialog,
    shell_open, trim_working_set,
};
use crate::state::{AppMsg, AppState, WakeChannel, APP_VERSION, CABLE_URL, WEBSITE_URL, WM_APP_WAKE};
use crate::tray::{
    TrayIcon, MENU_OPEN, MENU_PRESET_BASE, MENU_QUIT, MENU_TOGGLE_AUTO, MENU_TOGGLE_BYPASS,
    MENU_TOGGLE_MINI, MENU_TOGGLE_ON, NIN_BALLOONUSERCLICK, NIN_KEYSELECT, NIN_SELECT,
    WM_CONTEXTMENU_TRAY, WM_TRAY_CALLBACK,
};
use crate::dwm_mirror::LiveVideoMirror;
use crate::ui::d2d::{AlbumArtCache, D2dCanvas, D2dShared};
use crate::ui::flyout::{draw_tray_flyout, flyout_height, FLYOUT_WIDTH};
use crate::ui::mini_player::{draw_mini_player, mini_size, mini_video_rect};
use crate::ui::pages::{draw_main_window, PageId, UiAction};
use crate::ui::theme::{Theme, ThemeStyle};
use crate::ui::widgets::{InputState, UiMemory};

const SHOW_EVENT_NAME: &str = "Local\\NavTune.Show";
const QUIT_EVENT_NAME: &str = "Local\\NavTune.Quit";

const TIMER_HOUSEKEEPING: usize = 1;
const TIMER_LIVE_UI: usize = 2;

fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

fn signal_named_event(name: &str) {
    let w = to_wide(name);
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(w.as_ptr())) {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}

fn start_helper(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        let is_navtune = exe
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("NavTune.exe"))
            .unwrap_or(false);
        if !is_navtune {
            return;
        }
        let _ = Command::new(exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if let Ok(data) = std::env::var("NAVTUNE_DATA") {
        if !data.is_empty() {
            SettingsStore::set_folder(data);
        }
    }

    // 1. Helper modes run BEFORE touching COM, Direct2D, or UI (~1 MB RAM!)
    if args.iter().any(|a| a == "--quit") {
        signal_named_event(QUIT_EVENT_NAME);
        return;
    }
    if let Some(owner) = value_after(&args, "--spawn-watchdog") {
        start_helper(&["--watchdog", owner]);
        return;
    }
    if let Some(watched) = value_after(&args, "--watchdog") {
        if let Ok(pid) = watched.parse::<u32>() {
            trim_working_set();
            let code = Recovery::run_watchdog(pid);
            std::process::exit(code);
        }
        return;
    }
    if args.iter().any(|a| a == "--restore-audio") {
        if Recovery::is_navtune_running() {
            return;
        }
        let mut changes = Recovery::load();
        if !changes.is_empty() {
            Recovery::undo(&mut changes);
        } else {
            Recovery::restore_at_sign_in(false);
        }
        return;
    }
    if let Some(folder) = value_after(&args, "--screenshots") {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let code = ui::screenshots::run(folder, &args);
        std::process::exit(code);
    }

    // 2. Single-instance guard
    let mutex_w = to_wide(INSTANCE_MUTEX_NAME);
    let instance_mutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())) };
    let Ok(instance_mutex) = instance_mutex else {
        return;
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        signal_named_event(SHOW_EVENT_NAME);
        unsafe {
            let _ = CloseHandle(instance_mutex);
        }
        return;
    }

    // 3. Spawn ultra-lightweight detached Rust watchdog
    let own_pid = std::process::id().to_string();
    start_helper(&["--spawn-watchdog", &own_pid]);

    // 4. Initialize STA COM + Per-Monitor DPI v2
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let start_hidden = args.iter().any(|a| a == "--background");
    run_app(start_hidden);

    unsafe {
        let _ = CloseHandle(instance_mutex);
    }
}

struct WindowHost {
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    icons: HashMap<String, Option<ID2D1Bitmap>>,
    art: AlbumArtCache,
    dpi: f32,
    logical_w: f32,
    logical_h: f32,
    input: InputState,
    mem: UiMemory,
}

impl WindowHost {
    fn invalidate(&self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }
}

struct AppHost {
    tray_hwnd: HWND,
    taskbar_created_msg: u32,
    tray: TrayIcon,
    state: AppState,
    dark_mode: bool,
    current_page: PageId,
    d2d: Option<D2dShared>,
    main_win: Option<WindowHost>,
    flyout_win: Option<WindowHost>,
    mini_win: Option<WindowHost>,
    mini_auto_opened: bool,
    video_mirror: LiveVideoMirror,
    last_flyout_closed: Instant,
    is_quitting: bool,
    live_timer_on: bool,
    stop_signal_event: HANDLE,
}

impl AppHost {
    fn effective_dark(&self) -> bool {
        ThemeStyle::parse(&self.state.config.theme_style).is_dark(self.dark_mode)
    }

    fn effective_theme(&self) -> Theme {
        Theme::for_style(
            ThemeStyle::parse(&self.state.config.theme_style),
            self.dark_mode,
        )
    }

    fn ensure_d2d(&mut self) -> Option<&mut D2dShared> {
        if self.d2d.is_none() {
            match D2dShared::new() {
                Ok(d) => self.d2d = Some(d),
                Err(e) => {
                    log::error(format!("D2D init failed: {e}"));
                    return None;
                }
            }
        }
        self.d2d.as_mut()
    }

    fn maybe_reclaim_ui_memory(&mut self) {
        if self.main_win.is_none() && self.flyout_win.is_none() && self.mini_win.is_none() {
            self.d2d = None;
            self.update_live_timer();
            trim_working_set();
        }
    }

    fn update_live_timer(&mut self) {
        let any_win =
            self.main_win.is_some() || self.flyout_win.is_some() || self.mini_win.is_some();
        self.state.set_media_fast_poll(any_win);
        let need = any_win && self.state.needs_live_animation();
        if need && !self.live_timer_on {
            unsafe {
                SetTimer(Some(self.tray_hwnd), TIMER_LIVE_UI, 33, None);
            }
            self.live_timer_on = true;
        } else if !need && self.live_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.tray_hwnd), TIMER_LIVE_UI);
            }
            self.live_timer_on = false;
        }
    }

    fn sync_tray(&mut self) {
        if self.state.dirty_tray {
            let tip = self.state.tray_tooltip();
            self.tray.update(self.state.is_on(), &tip);
            self.state.dirty_tray = false;
        }
    }

    fn repaint_visible(&self) {
        if let Some(ref w) = self.main_win {
            w.invalidate();
        }
        if let Some(ref f) = self.flyout_win {
            f.invalidate();
        }
        if let Some(ref m) = self.mini_win {
            m.invalidate();
        }
    }
}

// --- Re-entrancy-safe window lifecycle helpers (NEVER hold RefCell borrow across Win32 calls!) ---

fn show_main_window(rc: &Rc<RefCell<AppHost>>) {
    close_flyout(rc);

    let existing = {
        let h = rc.borrow();
        if h.is_quitting {
            return;
        }
        h.main_win.as_ref().map(|w| w.hwnd)
    };
    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    }

    let dark = is_system_dark_theme();
    let eff_dark = {
        let mut h = rc.borrow_mut();
        if h.ensure_d2d().is_none() {
            return;
        }
        h.dark_mode = dark;
        h.effective_dark()
    };

    let dpi = unsafe { GetDpiForSystem() } as f32;
    let scale = dpi / 96.0;
    let logical_w = 980.0f32;
    let logical_h = 680.0f32;
    let mut wr = RECT {
        left: 0,
        top: 0,
        right: (logical_w * scale).round() as i32,
        bottom: (logical_h * scale).round() as i32,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, WS_OVERLAPPEDWINDOW, false, WS_EX_APPWINDOW, dpi as u32);
    }
    let full_w = wr.right - wr.left;
    let full_h = wr.bottom - wr.top;
    let scr_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let scr_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = ((scr_w - full_w) / 2).max(20);
    let y = ((scr_h - full_h) / 2).max(20);

    let cls = to_wide("NavTuneMainWindow");
    let title = to_wide("NavTune");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            full_w,
            full_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    let raw_ptr = Rc::as_ptr(rc) as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr);
        apply_dwm_dark(hwnd, eff_dark);
    }

    let mut cr = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut cr) };
    let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    let cw = (cr.right - cr.left).max(1) as u32;
    let ch = (cr.bottom - cr.top).max(1) as u32;

    {
        let mut h = rc.borrow_mut();
        let rt = h
            .d2d
            .as_ref()
            .and_then(|d| d.create_hwnd_target(hwnd, cw, ch, win_dpi).ok());
        h.main_win = Some(WindowHost {
            hwnd,
            rt,
            icons: HashMap::new(),
            art: AlbumArtCache::default(),
            dpi: win_dpi,
            logical_w: cw as f32 * 96.0 / win_dpi,
            logical_h: ch as f32 * 96.0 / win_dpi,
            input: InputState {
                mx: -9999.0,
                my: -9999.0,
                ..Default::default()
            },
            mem: UiMemory::default(),
        });
        if h.current_page == PageId::Apps {
            h.state.refresh_apps();
        }
        h.update_live_timer();
    }

    // Borrow is dropped before ShowWindow (which synchronously fires WM_SIZE / WM_PAINT)!
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn toggle_flyout(rc: &Rc<RefCell<AppHost>>) {
    let (is_open, just_closed) = {
        let h = rc.borrow();
        (
            h.flyout_win.is_some(),
            h.last_flyout_closed.elapsed() < Duration::from_millis(260),
        )
    };
    if is_open {
        close_flyout(rc);
    } else if !just_closed {
        open_flyout(rc);
    }
}

fn open_flyout(rc: &Rc<RefCell<AppHost>>) {
    let dark = is_system_dark_theme();
    let (tray_hwnd, anchor, lh, eff_dark) = {
        let mut h = rc.borrow_mut();
        if h.is_quitting {
            return;
        }
        h.state.refresh_apps();
        if h.ensure_d2d().is_none() {
            return;
        }
        h.dark_mode = dark;
        (h.tray_hwnd, h.tray.bounds(), flyout_height(&h.state), h.effective_dark())
    };

    let mut cursor = POINT::default();
    let _ = unsafe { GetCursorPos(&mut cursor) };
    let ref_pt = anchor
        .map(|r| POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        })
        .unwrap_or(cursor);

    let monitor = unsafe { MonitorFromPoint(ref_pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut mi) };
    let work = mi.rcWork;

    let dpi = unsafe { GetDpiForSystem() }.max(96) as f32;
    let scale = dpi / 96.0;
    let lw = FLYOUT_WIDTH;
    let pw = (lw * scale).round() as i32;
    let ph = (lh * scale).round() as i32;
    let gap = (10.0 * scale).round() as i32;

    let mut x = ref_pt.x - pw / 2;
    let mut y = work.bottom - ph - gap;
    if let Some(a) = anchor {
        if a.top < (work.top + work.bottom) / 2 {
            y = work.top + gap;
        }
    }
    x = x.clamp(work.left + gap, (work.right - pw - gap).max(work.left + gap));
    y = y.clamp(work.top + gap, (work.bottom - ph - gap).max(work.top + gap));

    let cls = to_wide("NavTuneTrayFlyout");
    let title = to_wide("NavTune");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            pw,
            ph,
            Some(tray_hwnd),
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    let raw_ptr = Rc::as_ptr(rc) as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr);
        apply_dwm_dark(hwnd, eff_dark);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            4,
        );
    }

    let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    {
        let mut h = rc.borrow_mut();
        let rt = h
            .d2d
            .as_ref()
            .and_then(|d| d.create_hwnd_target(hwnd, pw as u32, ph as u32, win_dpi).ok());
        h.flyout_win = Some(WindowHost {
            hwnd,
            rt,
            icons: HashMap::new(),
            art: AlbumArtCache::default(),
            dpi: win_dpi,
            logical_w: pw as f32 * 96.0 / win_dpi,
            logical_h: ph as f32 * 96.0 / win_dpi,
            input: InputState {
                mx: -9999.0,
                my: -9999.0,
                ..Default::default()
            },
            mem: UiMemory::default(),
        });
        h.update_live_timer();
    }

    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn close_flyout(rc: &Rc<RefCell<AppHost>>) {
    let hwnd_opt = {
        let mut h = rc.borrow_mut();
        if let Some(mut fw) = h.flyout_win.take() {
            fw.rt = None;
            fw.icons.clear();
            fw.art.clear();
            h.last_flyout_closed = Instant::now();
            Some(fw.hwnd)
        } else {
            None
        }
    };
    if let Some(hwnd) = hwnd_opt {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        rc.borrow_mut().maybe_reclaim_ui_memory();
    }
}

fn toggle_mini_player(rc: &Rc<RefCell<AppHost>>) {
    let is_open = rc.borrow().mini_win.is_some();
    if is_open {
        close_mini_player(rc, true);
    } else {
        open_mini_player(rc, true);
    }
}

fn open_mini_player(rc: &Rc<RefCell<AppHost>>, manual: bool) {
    let existing = {
        let mut h = rc.borrow_mut();
        if h.is_quitting {
            return;
        }
        if manual {
            h.state.mini_dismissed = false;
            h.mini_auto_opened = false;
        }
        h.mini_win.as_ref().map(|w| w.hwnd)
    };
    if let Some(hwnd) = existing {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    }

    let dark = is_system_dark_theme();
    let (tray_hwnd, saved_pos, (lw, lh), eff_dark) = {
        let mut h = rc.borrow_mut();
        if h.ensure_d2d().is_none() {
            return;
        }
        h.dark_mode = dark;
        let pos = h.state.config.mini_pos_x.zip(h.state.config.mini_pos_y);
        (h.tray_hwnd, pos, mini_size(&h.state), h.effective_dark())
    };

    let dpi = unsafe { GetDpiForSystem() }.max(96) as f32;
    let scale = dpi / 96.0;
    let pw = (lw * scale).round() as i32;
    let ph = (lh * scale).round() as i32;
    let margin = (18.0 * scale).round() as i32;

    let ref_pt = saved_pos
        .map(|(sx, sy)| POINT {
            x: sx + pw / 2,
            y: sy + ph / 2,
        })
        .unwrap_or(POINT { x: 0, y: 0 });
    let monitor = unsafe { MonitorFromPoint(ref_pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut mi) };
    let work = mi.rcWork;

    let (x, y) = if let Some((sx, sy)) = saved_pos {
        (
            sx.clamp(work.left + 8, (work.right - pw - 8).max(work.left + 8)),
            sy.clamp(work.top + 8, (work.bottom - ph - 8).max(work.top + 8)),
        )
    } else {
        (
            (work.right - pw - margin).max(work.left + 8),
            (work.bottom - ph - margin).max(work.top + 8),
        )
    };

    let cls = to_wide("NavTuneMiniPlayer");
    let title = to_wide("NavTune Mini");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            pw,
            ph,
            Some(tray_hwnd),
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    let raw_ptr = Rc::as_ptr(rc) as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr);
        apply_dwm_dark(hwnd, eff_dark);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            4,
        );
    }

    let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    {
        let mut h = rc.borrow_mut();
        let rt = h
            .d2d
            .as_ref()
            .and_then(|d| d.create_hwnd_target(hwnd, pw as u32, ph as u32, win_dpi).ok());
        h.mini_win = Some(WindowHost {
            hwnd,
            rt,
            icons: HashMap::new(),
            art: AlbumArtCache::default(),
            dpi: win_dpi,
            logical_w: pw as f32 * 96.0 / win_dpi,
            logical_h: ph as f32 * 96.0 / win_dpi,
            input: InputState {
                mx: -9999.0,
                my: -9999.0,
                ..Default::default()
            },
            mem: UiMemory::default(),
        });
        h.mini_auto_opened = !manual;
        h.update_live_timer();
    }

    // Show smoothly in the corner without stealing keyboard focus from active apps!
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            pw,
            ph,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    sync_mini_video_mirror(rc);
}

fn close_mini_player(rc: &Rc<RefCell<AppHost>>, user_dismissed: bool) {
    let hwnd_opt = {
        let mut h = rc.borrow_mut();
        h.video_mirror.clear();
        h.mini_auto_opened = false;
        if user_dismissed {
            h.state.mini_dismissed = true;
        }
        if let Some(mut mw) = h.mini_win.take() {
            mw.rt = None;
            mw.icons.clear();
            mw.art.clear();
            Some(mw.hwnd)
        } else {
            None
        }
    };
    if let Some(hwnd) = hwnd_opt {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        rc.borrow_mut().maybe_reclaim_ui_memory();
    }
}

fn resize_mini_player_for_mode(rc: &Rc<RefCell<AppHost>>) {
    let info = {
        let Ok(h) = rc.try_borrow() else { return };
        h.mini_win.as_ref().map(|mw| (mw.hwnd, mw.dpi, mini_size(&h.state)))
    };
    let Some((hwnd, dpi, (lw, lh))) = info else {
        return;
    };
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return;
    }
    let scale = dpi / 96.0;
    let new_pw = (lw * scale).round() as i32;
    let new_ph = (lh * scale).round() as i32;

    // Anchor bottom-right corner so expanding to Live Video grows UPWARD above the taskbar
    let mut new_x = wr.right - new_pw;
    let mut new_y = wr.bottom - new_ph;

    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: (wr.left + wr.right) / 2,
                y: (wr.top + wr.bottom) / 2,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        let work = mi.rcWork;
        new_x = new_x.clamp(work.left + 8, (work.right - new_pw - 8).max(work.left + 8));
        new_y = new_y.clamp(work.top + 8, (work.bottom - new_ph - 8).max(work.top + 8));
    }

    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            new_x,
            new_y,
            new_pw,
            new_ph,
            SWP_NOACTIVATE,
        );
    }

    if let Ok(mut h) = rc.try_borrow_mut() {
        if let Some(ref mut mw) = h.mini_win {
            mw.logical_w = new_pw as f32 * 96.0 / mw.dpi;
            mw.logical_h = new_ph as f32 * 96.0 / mw.dpi;
            if let Some(ref rt) = mw.rt {
                let _ = unsafe {
                    rt.Resize(&D2D_SIZE_U {
                        width: new_pw.max(1) as u32,
                        height: new_ph.max(1) as u32,
                    })
                };
            }
            mw.invalidate();
        }
    }
}

fn open_mini_preset_menu(rc: &Rc<RefCell<AppHost>>) {
    let (hwnd, presets, active_id) = {
        let Ok(h) = rc.try_borrow() else { return };
        let Some(ref mw) = h.mini_win else { return };
        let list: Vec<(String, String)> = h
            .state
            .all_presets()
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        (mw.hwnd, list, h.state.sound.preset_id.clone())
    };
    if presets.is_empty() {
        return;
    }

    let picked_id = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, (id, name)) in presets.iter().enumerate() {
            let text_w = to_wide(name);
            let flags = MF_STRING
                | if active_id == *id {
                    MF_CHECKED
                } else {
                    Default::default()
                };
            let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(text_w.as_ptr()));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        if cmd.0 > 0 {
            presets.get((cmd.0 - 1) as usize).map(|(id, _)| id.clone())
        } else {
            None
        }
    };

    if let Some(id) = picked_id {
        if let Ok(mut h) = rc.try_borrow_mut() {
            h.state.apply_preset_by_id(&id);
        }
    }
}

fn sync_mini_video_mirror(rc: &Rc<RefCell<AppHost>>) {
    let Ok(mut h) = rc.try_borrow_mut() else { return };
    if !h.state.mini_video_mode {
        h.video_mirror.clear();
        if h.state.mini_video_status.is_some() {
            h.state.mini_video_status = None;
        }
        return;
    }
    let Some((hwnd, dpi, lw, lh)) = h
        .mini_win
        .as_ref()
        .map(|mw| (mw.hwnd, mw.dpi, mw.logical_w, mw.logical_h))
    else {
        h.video_mirror.clear();
        return;
    };
    let scale = dpi / 96.0;
    let vr = mini_video_rect(lw, lh);
    let dest = RECT {
        left: (vr.x * scale).round() as i32,
        top: (vr.y * scale).round() as i32,
        right: (vr.right() * scale).round() as i32,
        bottom: (vr.bottom() * scale).round() as i32,
    };
    let crop = h.state.mini_video_crop;
    let media = h.state.media.clone();
    let status = h.video_mirror.sync(hwnd, dest, media.as_ref(), crop);
    if h.state.mini_video_status != status {
        h.state.mini_video_status = status;
        if let Some(ref mw) = h.mini_win {
            mw.invalidate();
        }
    }
}

fn process_mini_auto_requests(rc: &Rc<RefCell<AppHost>>) {
    let (open_req, close_req) = {
        let Ok(mut h) = rc.try_borrow_mut() else { return };
        let o = h.state.auto_open_mini_requested;
        h.state.auto_open_mini_requested = false;
        let c = h.state.auto_close_mini_requested;
        h.state.auto_close_mini_requested = false;
        let should_open = o && h.state.config.auto_mini_player && h.state.config.has_onboarded;
        let should_close = c && h.mini_auto_opened && h.mini_win.is_some();
        (should_open, should_close)
    };
    if open_req {
        open_mini_player(rc, false);
    } else if close_req {
        close_mini_player(rc, false);
    }
}

fn close_main_window_to_tray(rc: &Rc<RefCell<AppHost>>) {
    let hwnd_opt = {
        let mut h = rc.borrow_mut();
        if let Some(mut mw) = h.main_win.take() {
            mw.rt = None;
            mw.icons.clear();
            mw.art.clear();
            Some(mw.hwnd)
        } else {
            None
        }
    };
    if let Some(hwnd) = hwnd_opt {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        let mut h = rc.borrow_mut();
        if h.state.take_tray_hint() {
            h.tray.show_balloon(
                tr("NavTune vẫn đang chạy", "NavTune is still running"),
                tr(
                    "NavTune tiếp tục chỉnh âm ở khay hệ thống và đã giải phóng RAM giao diện. Bấm biểu tượng để chỉnh nhanh, chuột phải để thoát.",
                    "NavTune keeps shaping your sound from the tray and freed UI memory. Click the icon for quick controls, right-click to quit.",
                ),
            );
        }
        h.maybe_reclaim_ui_memory();
    }
}

fn quit_app(rc: &Rc<RefCell<AppHost>>) {
    close_flyout(rc);
    close_mini_player(rc, false);
    let (mw_hwnd, tray_hwnd, stop_ev) = {
        let mut h = rc.borrow_mut();
        if h.is_quitting {
            return;
        }
        h.is_quitting = true;
        log::info("Quitting");
        h.state.shutdown();
        let mw = h.main_win.take().map(|mut w| {
            w.rt = None;
            w.icons.clear();
            w.art.clear();
            w.hwnd
        });
        h.d2d = None;
        (mw, h.tray_hwnd, h.stop_signal_event)
    };
    if let Some(hwnd) = mw_hwnd {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
    }
    unsafe {
        let _ = KillTimer(Some(tray_hwnd), TIMER_HOUSEKEEPING);
        let _ = KillTimer(Some(tray_hwnd), TIMER_LIVE_UI);
        let _ = SetEvent(stop_ev);
        PostQuitMessage(0);
    }
}

fn sync_dwm_chrome(rc: &Rc<RefCell<AppHost>>) {
    let Ok(h) = rc.try_borrow() else { return };
    let eff_dark = h.effective_dark();
    if let Some(ref mw) = h.main_win {
        apply_dwm_dark(mw.hwnd, eff_dark);
        mw.invalidate();
    }
    if let Some(ref fw) = h.flyout_win {
        apply_dwm_dark(fw.hwnd, eff_dark);
        fw.invalidate();
    }
    if let Some(ref mp) = h.mini_win {
        apply_dwm_dark(mp.hwnd, eff_dark);
        mp.invalidate();
    }
}

fn execute_action(rc: &Rc<RefCell<AppHost>>, action: UiAction, owner: HWND) {
    let dark = rc.borrow().effective_dark();
    match action {
        UiAction::None => return,
        UiAction::SavePresetPrompt => {
            if let Some(name) = prompt_text_dialog(
                owner,
                tr("Lưu preset", "Save preset"),
                tr("Đặt tên cho đường EQ hiện tại:", "Name for the current EQ curve:"),
                "",
                tr("Lưu", "Save"),
                tr("Huỷ", "Cancel"),
                dark,
            ) {
                rc.borrow_mut().state.save_current_as_preset(&name);
            }
        }
        UiAction::RenamePresetPrompt(id, current) => {
            if let Some(name) = prompt_text_dialog(
                owner,
                tr("Đổi tên preset", "Rename preset"),
                tr("Nhập tên mới cho preset:", "Enter a new preset name:"),
                &current,
                tr("Lưu", "Save"),
                tr("Huỷ", "Cancel"),
                dark,
            ) {
                rc.borrow_mut().state.rename_preset(&id, &name);
            }
        }
        UiAction::ImportPresets => {
            if let Some(path) = open_json_dialog(owner, tr("Nhập preset", "Import presets")) {
                rc.borrow_mut().state.import_presets(&path);
            }
        }
        UiAction::ExportPresets => {
            if let Some(path) = save_json_dialog(
                owner,
                tr("Xuất preset", "Export presets"),
                "NavTune-presets.json",
            ) {
                rc.borrow_mut().state.export_presets(&path);
            }
        }
        UiAction::ResetAllSoundConfirm => {
            if confirm_dialog(
                owner,
                tr("Khôi phục cài đặt âm thanh?", "Reset sound settings?"),
                tr(
                    "EQ và hiệu ứng của mọi thiết bị sẽ về mặc định. Preset của anh vẫn được giữ.",
                    "EQ and effects for every device go back to default. Your presets are kept.",
                ),
            ) {
                rc.borrow_mut().state.reset_all_sound();
            }
        }
        UiAction::OpenCableUrl => shell_open(CABLE_URL),
        UiAction::OpenWebsite => shell_open(WEBSITE_URL),
        UiAction::OpenSoundSettings => shell_open("ms-settings:sound"),
        UiAction::OpenLogFolder => {
            let p = log::folder();
            let _ = std::fs::create_dir_all(&p);
            shell_open(&p.to_string_lossy());
        }
        UiAction::OpenMainWindow => show_main_window(rc),
        UiAction::ToggleMiniPlayer => {
            close_flyout(rc);
            toggle_mini_player(rc);
        }
        UiAction::ToggleMiniVideo => {
            {
                let mut h = rc.borrow_mut();
                h.state.mini_video_mode = !h.state.mini_video_mode;
                if !h.state.mini_video_mode {
                    h.video_mirror.clear();
                    h.state.mini_video_status = None;
                }
            }
            resize_mini_player_for_mode(rc);
            sync_mini_video_mirror(rc);
        }
        UiAction::ToggleMiniVideoCrop => {
            rc.borrow_mut().state.mini_video_crop = !rc.borrow().state.mini_video_crop;
            sync_mini_video_mirror(rc);
        }
        UiAction::CycleThemeStyle => {
            rc.borrow_mut().state.cycle_theme_style();
            sync_dwm_chrome(rc);
        }
        UiAction::SyncThemeChrome => {
            sync_dwm_chrome(rc);
        }
        UiAction::SyncMiniMode => {
            if !rc.borrow().state.mini_video_mode {
                let mut h = rc.borrow_mut();
                h.video_mirror.clear();
                h.state.mini_video_status = None;
            }
            resize_mini_player_for_mode(rc);
            sync_mini_video_mirror(rc);
        }
        UiAction::OpenMiniPresetMenu => open_mini_preset_menu(rc),
        UiAction::CloseMiniPlayer => close_mini_player(rc, true),
        UiAction::QuitApp => quit_app(rc),
    }
    let mut h = rc.borrow_mut();
    h.sync_tray();
    h.repaint_visible();
}

fn apply_dwm_dark(hwnd: HWND, dark: bool) {
    let val: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &val as *const _ as *const c_void,
            4,
        );
    }
}

fn run_app(start_hidden: bool) {
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let app_icon = unsafe { LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16)).unwrap_or_default() };
    let arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

    let register = |name: &str,
                    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                    style: windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES| {
        let cls = to_wide(name);
        let wc = WNDCLASSW {
            style,
            lpfnWndProc: Some(proc),
            hInstance: hinst.into(),
            hIcon: app_icon,
            hCursor: arrow,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };
    };

    register("NavTuneTrayHost", tray_wnd_proc, Default::default());
    register("NavTuneMainWindow", main_wnd_proc, CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS);
    register("NavTuneTrayFlyout", flyout_wnd_proc, CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS);
    register("NavTuneMiniPlayer", mini_wnd_proc, CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS);

    let tray_cls = to_wide("NavTuneTrayHost");
    let tray_title = to_wide("NavTuneTray");
    let tray_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(tray_cls.as_ptr()),
            PCWSTR(tray_title.as_ptr()),
            WS_POPUP,
            -32000,
            -32000,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }
    .expect("create tray host window");

    let taskbar_msg = unsafe {
        let w = to_wide("TaskbarCreated");
        RegisterWindowMessageW(PCWSTR(w.as_ptr()))
    };

    log::info(format!("NavTune {APP_VERSION} (Rust) starting"));
    let wake = WakeChannel::new(tray_hwnd);
    let state = AppState::new(wake.clone(), false);
    let tray = TrayIcon::new(tray_hwnd, state.is_on(), &state.tray_tooltip());

    // Named events listener thread (Show / Quit / Stop)
    let show_w = to_wide(SHOW_EVENT_NAME);
    let quit_w = to_wide(QUIT_EVENT_NAME);
    let show_ev = unsafe { CreateEventW(None, false, false, PCWSTR(show_w.as_ptr())) }.unwrap_or_default();
    let quit_ev = unsafe { CreateEventW(None, false, false, PCWSTR(quit_w.as_ptr())) }.unwrap_or_default();
    let stop_ev = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap_or_default();

    let show_raw = show_ev.0 as usize;
    let quit_raw = quit_ev.0 as usize;
    let stop_raw = stop_ev.0 as usize;
    let wake_ev = wake.clone();
    thread::Builder::new()
        .name("NavTune IPC".into())
        .spawn(move || {
            let handles = [
                HANDLE(stop_raw as *mut c_void),
                HANDLE(show_raw as *mut c_void),
                HANDLE(quit_raw as *mut c_void),
            ];
            loop {
                let w = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                if w == WAIT_OBJECT_0 {
                    break;
                } else if w.0 == WAIT_OBJECT_0.0 + 1 {
                    wake_ev.send(AppMsg::ShowWindow);
                } else if w.0 == WAIT_OBJECT_0.0 + 2 {
                    wake_ev.send(AppMsg::QuitApp);
                    break;
                } else {
                    break;
                }
            }
            unsafe {
                if show_raw != 0 { let _ = CloseHandle(HANDLE(show_raw as *mut c_void)); }
                if quit_raw != 0 { let _ = CloseHandle(HANDLE(quit_raw as *mut c_void)); }
                if stop_raw != 0 { let _ = CloseHandle(HANDLE(stop_raw as *mut c_void)); }
            }
        })
        .ok();

    let should_open = !start_hidden || !state.config.has_onboarded;
    let host = Rc::new(RefCell::new(AppHost {
        tray_hwnd,
        taskbar_created_msg: taskbar_msg,
        tray,
        state,
        dark_mode: is_system_dark_theme(),
        current_page: PageId::Equalizer,
        d2d: None,
        main_win: None,
        flyout_win: None,
        mini_win: None,
        mini_auto_opened: false,
        video_mirror: LiveVideoMirror::default(),
        last_flyout_closed: Instant::now() - Duration::from_secs(5),
        is_quitting: false,
        live_timer_on: false,
        stop_signal_event: stop_ev,
    }));

    let host_raw = Rc::into_raw(host.clone()) as isize;
    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, host_raw);
        SetTimer(Some(tray_hwnd), TIMER_HOUSEKEEPING, 250, None);
    }

    if should_open {
        show_main_window(&host);
    } else {
        trim_working_set();
    }

    let mut msg = MSG::default();
    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if !got.as_bool() {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(tray_hwnd);
        let _ = Rc::from_raw(host_raw as *const RefCell<AppHost>);
    }
}

fn with_host<F: FnOnce(&Rc<RefCell<AppHost>>)>(hwnd: HWND, f: F) {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<AppHost>;
    if raw.is_null() {
        return;
    }
    unsafe {
        Rc::increment_strong_count(raw);
        let rc = Rc::from_raw(raw);
        f(&rc);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<AppHost>;
    if !raw.is_null() {
        let taskbar_msg = unsafe { (*raw).try_borrow().map(|h| h.taskbar_created_msg).unwrap_or(0) };
        if msg == taskbar_msg && taskbar_msg != 0 {
            with_host(hwnd, |rc| {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.tray.add();
                }
            });
            return LRESULT(0);
        }
        match msg {
            WM_APP_WAKE => {
                with_host(hwnd, |rc| {
                    let (show, quit) = {
                        let Ok(mut h) = rc.try_borrow_mut() else { return };
                        let res = h.state.process_messages();
                        h.sync_tray();
                        h.update_live_timer();
                        if h.state.dirty_ui {
                            h.state.dirty_ui = false;
                            h.repaint_visible();
                        }
                        res
                    };
                    if quit {
                        quit_app(rc);
                    } else if show {
                        show_main_window(rc);
                    } else {
                        process_mini_auto_requests(rc);
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER => {
                let tid = wparam.0;
                with_host(hwnd, |rc| {
                    {
                        let Ok(mut h) = rc.try_borrow_mut() else { return };
                        if tid == TIMER_HOUSEKEEPING {
                            let watching_apps = h.flyout_win.is_some()
                                || (h.main_win.is_some() && h.current_page == PageId::Apps);
                            h.state.tick_timers(watching_apps);
                            h.sync_tray();
                            h.update_live_timer();
                            if h.state.dirty_ui {
                                h.state.dirty_ui = false;
                                h.repaint_visible();
                            }
                        } else if tid == TIMER_LIVE_UI {
                            h.state.tick_timers(false);
                            h.repaint_visible();
                            h.update_live_timer();
                        }
                    }
                    if tid == TIMER_HOUSEKEEPING {
                        process_mini_auto_requests(rc);
                        sync_mini_video_mirror(rc);
                    }
                });
                return LRESULT(0);
            }
            WM_TRAY_CALLBACK => {
                let code = (lparam.0 & 0xFFFF) as u32;
                match code {
                    NIN_SELECT | NIN_KEYSELECT => {
                        with_host(hwnd, |rc| toggle_flyout(rc));
                    }
                    NIN_BALLOONUSERCLICK => {
                        with_host(hwnd, |rc| show_main_window(rc));
                    }
                    WM_CONTEXTMENU_TRAY => {
                        with_host(hwnd, |rc| {
                            // Snapshot data, drop borrow BEFORE blocking TrackPopupMenuEx!
                            let (is_on, bypass, auto_p, mini_open, cur_id, presets) = {
                                let h = rc.borrow();
                                (
                                    h.state.is_on(),
                                    h.state.bypass,
                                    h.state.config.auto_preset,
                                    h.mini_win.is_some(),
                                    h.state.sound.preset_id.clone(),
                                    h.state.all_presets(),
                                )
                            };
                            let cmd = rc.borrow().tray.show_context_menu(
                                is_on, bypass, auto_p, mini_open, &cur_id, &presets,
                            );
                            if let Some(c) = cmd {
                                match c {
                                    MENU_OPEN => show_main_window(rc),
                                    MENU_TOGGLE_MINI => toggle_mini_player(rc),
                                    MENU_TOGGLE_ON => {
                                        let mut h = rc.borrow_mut();
                                        let next = !h.state.is_on();
                                        h.state.set_is_on(next);
                                        h.sync_tray();
                                        h.repaint_visible();
                                    }
                                    MENU_TOGGLE_BYPASS => {
                                        let mut h = rc.borrow_mut();
                                        let next = !h.state.bypass;
                                        h.state.set_bypass(next);
                                        h.sync_tray();
                                        h.repaint_visible();
                                    }
                                    MENU_TOGGLE_AUTO => {
                                        let mut h = rc.borrow_mut();
                                        let next = !h.state.config.auto_preset;
                                        h.state.set_auto_preset(next);
                                        h.sync_tray();
                                        h.repaint_visible();
                                    }
                                    MENU_QUIT => quit_app(rc),
                                    p if p >= MENU_PRESET_BASE => {
                                        let mut h = rc.borrow_mut();
                                        let idx = (p - MENU_PRESET_BASE) as usize;
                                        let presets = h.state.all_presets();
                                        if let Some(preset) = presets.get(idx) {
                                            h.state.apply_preset(preset, false);
                                            h.sync_tray();
                                            h.repaint_visible();
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        });
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_POWERBROADCAST => {
                if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize
                    || wparam.0 == PBT_APMRESUMESUSPEND as usize
                {
                    with_host(hwnd, |rc| {
                        if let Ok(mut h) = rc.try_borrow_mut() {
                            h.state.on_power_resume();
                        }
                    });
                }
                return LRESULT(1);
            }
            WM_SETTINGCHANGE => {
                with_host(hwnd, |rc| {
                    let Ok(mut h) = rc.try_borrow_mut() else { return };
                    let dark = is_system_dark_theme();
                    if dark != h.dark_mode {
                        h.dark_mode = dark;
                        let eff = h.effective_dark();
                        if let Some(ref mw) = h.main_win {
                            apply_dwm_dark(mw.hwnd, eff);
                            mw.invalidate();
                        }
                        if let Some(ref fw) = h.flyout_win {
                            apply_dwm_dark(fw.hwnd, eff);
                            fw.invalidate();
                        }
                        if let Some(ref mp) = h.mini_win {
                            apply_dwm_dark(mp.hwnd, eff);
                            mp.invalidate();
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    with_host(hwnd, |rc| quit_app(rc));
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
                let scale = dpi / 96.0;
                unsafe {
                    (*mmi).ptMinTrackSize.x = (860.0 * scale).round() as i32;
                    (*mmi).ptMinTrackSize.y = (580.0 * scale).round() as i32;
                }
            }
            return LRESULT(0);
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_host(hwnd, |rc| {
                let Ok(mut host) = rc.try_borrow_mut() else {
                    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
                    return;
                };
                if let Some(ref mut mw) = host.main_win {
                    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
                    mw.dpi = dpi;
                    mw.logical_w = w.max(1) as f32 * 96.0 / dpi;
                    mw.logical_h = h.max(1) as f32 * 96.0 / dpi;
                    if let Some(ref rt) = mw.rt {
                        let _ = unsafe {
                            rt.Resize(&D2D_SIZE_U {
                                width: w.max(1),
                                height: h.max(1),
                            })
                        };
                        unsafe { rt.SetDpi(dpi, dpi) };
                    }
                    mw.invalidate();
                }
            });
            with_host(hwnd, |rc| sync_mini_video_mirror(rc));
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                let r = unsafe { *suggested };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE,
                    );
                }
            }
            with_host(hwnd, |rc| {
                let Ok(mut host) = rc.try_borrow_mut() else { return };
                if let Some(ref mut mw) = host.main_win {
                    mw.dpi = new_dpi.max(96.0);
                    if let Some(ref rt) = mw.rt {
                        unsafe { rt.SetDpi(mw.dpi, mw.dpi) };
                    }
                    mw.invalidate();
                }
            });
            with_host(hwnd, |rc| sync_mini_video_mirror(rc));
            return LRESULT(0);
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL => {
            with_host(hwnd, |rc| {
                let prev_page = rc.borrow().current_page;
                let mut do_paint = false;
                {
                    let Ok(mut host) = rc.try_borrow_mut() else { return };
                    if let Some(ref mut mw) = host.main_win {
                        let scale = mw.dpi / 96.0;
                        match msg {
                            WM_MOUSEMOVE => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                do_paint = true;
                            }
                            WM_LBUTTONDOWN => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                mw.input.left_down = true;
                                mw.input.left_pressed = true;
                                unsafe { SetCapture(hwnd) };
                                do_paint = true;
                            }
                            WM_LBUTTONUP => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                mw.input.left_down = false;
                                mw.input.left_released = true;
                                unsafe { let _ = ReleaseCapture(); }
                                do_paint = true;
                            }
                            WM_LBUTTONDBLCLK => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                mw.input.double_clicked = true;
                                do_paint = true;
                            }
                            WM_MOUSEWHEEL => {
                                let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                                mw.input.wheel_y = delta;
                                do_paint = true;
                            }
                            _ => {}
                        }
                    }
                }
                if do_paint {
                    paint_main_window(rc, hwnd);
                    let cur_page = rc.borrow().current_page;
                    if cur_page == PageId::Apps && prev_page != PageId::Apps {
                        rc.borrow_mut().state.refresh_apps();
                        paint_main_window(rc, hwnd);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) == 1 {
                let mut hand = false;
                with_host(hwnd, |rc| {
                    if let Ok(h) = rc.try_borrow() {
                        if let Some(ref mw) = h.main_win {
                            hand = mw.mem.cursor_hand;
                        }
                    }
                });
                let cur = unsafe { LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or_default() };
                unsafe { SetCursor(Some(cur)) };
                return LRESULT(1);
            }
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            if ctrl && vk == b'B' as u16 {
                with_host(hwnd, |rc| {
                    let Ok(mut h) = rc.try_borrow_mut() else { return };
                    if h.state.is_on() {
                        let next = !h.state.bypass;
                        h.state.set_bypass(next);
                        h.sync_tray();
                        h.repaint_visible();
                    }
                });
                return LRESULT(0);
            }
            if ctrl && vk == b'M' as u16 {
                with_host(hwnd, |rc| toggle_mini_player(rc));
                return LRESULT(0);
            }
            if ctrl && vk == VK_LEFT.0 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.state.media_prev();
                    }
                });
                return LRESULT(0);
            }
            if ctrl && vk == VK_RIGHT.0 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.state.media_next();
                    }
                });
                return LRESULT(0);
            }
            if vk == VK_SPACE.0 {
                with_host(hwnd, |rc| {
                    let Ok(mut h) = rc.try_borrow_mut() else { return };
                    let blocked = h.state.is_welcome_visible()
                        || h.main_win.as_ref().map(|w| w.mem.open_dropdown.is_some()).unwrap_or(false);
                    if !blocked && h.state.media.is_some() {
                        h.state.media_toggle_play();
                        h.repaint_visible();
                    }
                });
                return LRESULT(0);
            }
            if vk == VK_ESCAPE.0 {
                with_host(hwnd, |rc| {
                    let Ok(mut h) = rc.try_borrow_mut() else { return };
                    if let Some(ref mut mw) = h.main_win {
                        if mw.mem.open_dropdown.is_some() {
                            mw.mem.open_dropdown = None;
                            mw.invalidate();
                        }
                    }
                });
                return LRESULT(0);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe { BeginPaint(hwnd, &mut ps) };
            with_host(hwnd, |rc| paint_main_window(rc, hwnd));
            unsafe { let _ = EndPaint(hwnd, &ps); }
            return LRESULT(0);
        }
        WM_CLOSE => {
            with_host(hwnd, |rc| {
                let close_to_tray = rc.borrow().state.config.close_to_tray;
                if close_to_tray {
                    close_main_window_to_tray(rc);
                } else {
                    quit_app(rc);
                }
            });
            return LRESULT(0);
        }
        WM_DESTROY => return LRESULT(0),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn paint_main_window(rc: &Rc<RefCell<AppHost>>, hwnd: HWND) {
    let action = {
        let Ok(mut host_ref) = rc.try_borrow_mut() else {
            return;
        };
        let host = &mut *host_ref;
        let theme = host.effective_theme();
        let (Some(d2d), Some(mw)) = (host.d2d.as_mut(), host.main_win.as_mut()) else {
            return;
        };
        if mw.rt.is_none() {
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let cw = (cr.right - cr.left).max(1) as u32;
            let ch = (cr.bottom - cr.top).max(1) as u32;
            mw.rt = d2d.create_hwnd_target(hwnd, cw, ch, mw.dpi).ok();
        }
        let Some(rt) = mw.rt.clone() else { return };
        let rt_base: ID2D1RenderTarget = rt.cast().unwrap();

        let Ok(mut canvas) = D2dCanvas::new(rt_base, d2d, &mut mw.icons, &mut mw.art) else {
            return;
        };
        unsafe {
            canvas.rt.BeginDraw();
            canvas.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        let act = draw_main_window(
            &mut canvas,
            &theme,
            &mut host.state,
            &mut host.current_page,
            &mut mw.input,
            &mut mw.mem,
            mw.logical_w,
            mw.logical_h,
        );
        let end_res = unsafe { canvas.rt.EndDraw(None, None) };
        mw.input.left_pressed = false;
        mw.input.left_released = false;
        mw.input.double_clicked = false;
        mw.input.wheel_y = 0.0;
        let want_more = mw.mem.want_repaint;
        mw.mem.want_repaint = false;

        if end_res.is_err() {
            mw.rt = None;
            mw.icons.clear();
            mw.art.clear();
            mw.invalidate();
        } else if want_more {
            mw.invalidate();
        }
        host.sync_tray();
        host.update_live_timer();
        act
    };

    if !matches!(action, UiAction::None) {
        execute_action(rc, action, hwnd);
    }
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                with_host(hwnd, |rc| close_flyout(rc));
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                with_host(hwnd, |rc| close_flyout(rc));
                return LRESULT(0);
            }
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL => {
            with_host(hwnd, |rc| {
                let mut do_paint = false;
                {
                    let Ok(mut host) = rc.try_borrow_mut() else { return };
                    if let Some(ref mut fw) = host.flyout_win {
                        let scale = fw.dpi / 96.0;
                        match msg {
                            WM_MOUSEMOVE => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                fw.input.mx = px as f32 / scale;
                                fw.input.my = py as f32 / scale;
                                do_paint = true;
                            }
                            WM_LBUTTONDOWN => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                fw.input.mx = px as f32 / scale;
                                fw.input.my = py as f32 / scale;
                                fw.input.left_down = true;
                                fw.input.left_pressed = true;
                                unsafe { SetCapture(hwnd) };
                                do_paint = true;
                            }
                            WM_LBUTTONUP => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                fw.input.mx = px as f32 / scale;
                                fw.input.my = py as f32 / scale;
                                fw.input.left_down = false;
                                fw.input.left_released = true;
                                unsafe { let _ = ReleaseCapture(); }
                                do_paint = true;
                            }
                            WM_LBUTTONDBLCLK => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                fw.input.mx = px as f32 / scale;
                                fw.input.my = py as f32 / scale;
                                fw.input.double_clicked = true;
                                do_paint = true;
                            }
                            WM_MOUSEWHEEL => {
                                let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                                fw.input.wheel_y = delta;
                                do_paint = true;
                            }
                            _ => {}
                        }
                    }
                }
                if do_paint {
                    paint_flyout_window(rc, hwnd);
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) == 1 {
                let mut hand = false;
                with_host(hwnd, |rc| {
                    if let Ok(h) = rc.try_borrow() {
                        if let Some(ref fw) = h.flyout_win {
                            hand = fw.mem.cursor_hand;
                        }
                    }
                });
                let cur = unsafe { LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or_default() };
                unsafe { SetCursor(Some(cur)) };
                return LRESULT(1);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe { BeginPaint(hwnd, &mut ps) };
            with_host(hwnd, |rc| paint_flyout_window(rc, hwnd));
            unsafe { let _ = EndPaint(hwnd, &ps); }
            return LRESULT(0);
        }
        WM_CLOSE => {
            with_host(hwnd, |rc| close_flyout(rc));
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn paint_flyout_window(rc: &Rc<RefCell<AppHost>>, hwnd: HWND) {
    let (action, resize_to) = {
        let Ok(mut host_ref) = rc.try_borrow_mut() else {
            return;
        };
        let host = &mut *host_ref;
        let theme = host.effective_theme();
        let (Some(d2d), Some(fw)) = (host.d2d.as_mut(), host.flyout_win.as_mut()) else {
            return;
        };
        if fw.rt.is_none() {
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let cw = (cr.right - cr.left).max(1) as u32;
            let ch = (cr.bottom - cr.top).max(1) as u32;
            fw.rt = d2d.create_hwnd_target(hwnd, cw, ch, fw.dpi).ok();
        }
        let Some(rt) = fw.rt.clone() else { return };
        let rt_base: ID2D1RenderTarget = rt.cast().unwrap();

        let Ok(mut canvas) = D2dCanvas::new(rt_base, d2d, &mut fw.icons, &mut fw.art) else {
            return;
        };
        unsafe {
            canvas.rt.BeginDraw();
            canvas.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        let act = draw_tray_flyout(
            &mut canvas,
            &theme,
            &mut host.state,
            &mut fw.input,
            &mut fw.mem,
            fw.logical_w,
            fw.logical_h,
        );
        let end_res = unsafe { canvas.rt.EndDraw(None, None) };
        fw.input.left_pressed = false;
        fw.input.left_released = false;
        fw.input.double_clicked = false;
        fw.input.wheel_y = 0.0;
        let want_more = fw.mem.want_repaint;
        fw.mem.want_repaint = false;

        let wanted_h = flyout_height(&host.state);
        let resize_needed = if (wanted_h - fw.logical_h).abs() > 2.0 {
            Some((fw.dpi, wanted_h))
        } else {
            None
        };

        if end_res.is_err() {
            fw.rt = None;
            fw.icons.clear();
            fw.art.clear();
            fw.invalidate();
        } else if want_more {
            fw.invalidate();
        }
        host.sync_tray();
        host.update_live_timer();
        (act, resize_needed)
    };

    if let Some((dpi, new_lh)) = resize_to {
        let scale = dpi / 96.0;
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
            let pw = wr.right - wr.left;
            let new_ph = (new_lh * scale).round() as i32;
            let new_y = wr.bottom - new_ph;
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), wr.left, new_y, pw, new_ph, SWP_NOACTIVATE);
            }
            if let Ok(mut h) = rc.try_borrow_mut() {
                if let Some(ref mut fw) = h.flyout_win {
                    fw.logical_h = new_lh;
                    if let Some(ref rt) = fw.rt {
                        let _ = unsafe {
                            rt.Resize(&D2D_SIZE_U {
                                width: pw.max(1) as u32,
                                height: new_ph.max(1) as u32,
                            })
                        };
                    }
                    fw.invalidate();
                }
            }
        }
    }

    if !matches!(action, UiAction::None) {
        execute_action(rc, action, hwnd);
    }
}

unsafe extern "system" fn mini_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCHITTEST => {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                let (px, py) = unpack_lparam_xy(lparam);
                let (sx, sy) = (px as i32, py as i32);
                let border = 7;
                let left = sx >= wr.left && sx < wr.left + border;
                let right = sx <= wr.right && sx > wr.right - border;
                let top = sy >= wr.top && sy < wr.top + border;
                let bottom = sy <= wr.bottom && sy > wr.bottom - border;
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if hit != HTCLIENT {
                    return LRESULT(hit as isize);
                }
            }
            return LRESULT(HTCLIENT as isize);
        }
        WM_GETMINMAXINFO => {
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let mut dpi = 96.0f32;
            let mut min_lw = 248.0f32;
            let mut min_lh = 176.0f32;
            with_host(hwnd, |rc| {
                if let Ok(h) = rc.try_borrow() {
                    if let Some(ref mw) = h.mini_win {
                        dpi = mw.dpi;
                    }
                    if h.state.mini_video_mode {
                        min_lw = 300.0;
                        min_lh = 260.0;
                    } else if h.state.config.mini_portrait {
                        min_lw = 248.0;
                        min_lh = 260.0;
                    }
                }
            });
            let scale = dpi / 96.0;
            mmi.ptMinTrackSize.x = (min_lw * scale).round() as i32;
            mmi.ptMinTrackSize.y = (min_lh * scale).round() as i32;
            mmi.ptMaxTrackSize.x = (820.0 * scale).round() as i32;
            mmi.ptMaxTrackSize.y = (720.0 * scale).round() as i32;
            return LRESULT(0);
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_host(hwnd, |rc| {
                let Ok(mut host) = rc.try_borrow_mut() else {
                    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
                    return;
                };
                if let Some(ref mut mw) = host.mini_win {
                    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
                    mw.dpi = dpi;
                    mw.logical_w = w.max(1) as f32 * 96.0 / dpi;
                    mw.logical_h = h.max(1) as f32 * 96.0 / dpi;
                    if let Some(ref rt) = mw.rt {
                        let _ = unsafe {
                            rt.Resize(&D2D_SIZE_U {
                                width: w.max(1),
                                height: h.max(1),
                            })
                        };
                        unsafe { rt.SetDpi(dpi, dpi) };
                    }
                    mw.invalidate();
                }
            });
            with_host(hwnd, |rc| sync_mini_video_mirror(rc));
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            if vk == VK_ESCAPE.0 {
                with_host(hwnd, |rc| close_mini_player(rc, true));
                return LRESULT(0);
            }
            if vk == VK_SPACE.0 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.state.media_toggle_play();
                        h.repaint_visible();
                    }
                });
                return LRESULT(0);
            }
            if ctrl && vk == b'V' as u16 {
                with_host(hwnd, |rc| execute_action(rc, UiAction::ToggleMiniVideo, hwnd));
                return LRESULT(0);
            }
            if ctrl && vk == b'B' as u16 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        if h.state.is_on() {
                            let next = !h.state.bypass;
                            h.state.set_bypass(next);
                            h.sync_tray();
                            h.repaint_visible();
                        }
                    }
                });
                return LRESULT(0);
            }
            if ctrl && vk == VK_LEFT.0 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.state.media_prev();
                    }
                });
                return LRESULT(0);
            }
            if ctrl && vk == VK_RIGHT.0 {
                with_host(hwnd, |rc| {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.state.media_next();
                    }
                });
                return LRESULT(0);
            }
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                let r = unsafe { *suggested };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE,
                    );
                }
            }
            with_host(hwnd, |rc| {
                let Ok(mut host) = rc.try_borrow_mut() else { return };
                if let Some(ref mut mw) = host.mini_win {
                    mw.dpi = new_dpi.max(96.0);
                    let mut cr = RECT::default();
                    let _ = unsafe { GetClientRect(hwnd, &mut cr) };
                    let cw = (cr.right - cr.left).max(1) as u32;
                    let ch = (cr.bottom - cr.top).max(1) as u32;
                    mw.logical_w = cw as f32 * 96.0 / mw.dpi;
                    mw.logical_h = ch as f32 * 96.0 / mw.dpi;
                    if let Some(ref rt) = mw.rt {
                        let _ = unsafe { rt.Resize(&D2D_SIZE_U { width: cw, height: ch }) };
                        unsafe { rt.SetDpi(mw.dpi, mw.dpi) };
                    }
                    mw.invalidate();
                }
            });
            with_host(hwnd, |rc| sync_mini_video_mirror(rc));
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                with_host(hwnd, |rc| {
                    if let Ok(mut host) = rc.try_borrow_mut() {
                        host.state.set_mini_pos(wr.left, wr.top);
                    }
                });
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL => {
            with_host(hwnd, |rc| {
                let mut do_paint = false;
                let mut check_drag = false;
                {
                    let Ok(mut host) = rc.try_borrow_mut() else { return };
                    if let Some(ref mut mw) = host.mini_win {
                        let scale = mw.dpi / 96.0;
                        match msg {
                            WM_MOUSEMOVE => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                do_paint = true;
                            }
                            WM_LBUTTONDOWN => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                mw.input.left_down = true;
                                mw.input.left_pressed = true;
                                do_paint = true;
                                check_drag = true;
                            }
                            WM_LBUTTONUP => {
                                let (px, py) = unpack_lparam_xy(lparam);
                                mw.input.mx = px as f32 / scale;
                                mw.input.my = py as f32 / scale;
                                mw.input.left_down = false;
                                mw.input.left_released = true;
                                do_paint = true;
                            }
                            WM_MOUSEWHEEL => {
                                let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                                mw.input.wheel_y = delta;
                                do_paint = true;
                            }
                            _ => {}
                        }
                    }
                }
                if do_paint {
                    let hit_interactive = paint_mini_window(rc, hwnd);
                    if check_drag && !hit_interactive {
                        if let Ok(mut host) = rc.try_borrow_mut() {
                            if let Some(ref mut mw) = host.mini_win {
                                mw.input.left_down = false;
                            }
                        }
                        unsafe {
                            let _ = ReleaseCapture();
                            SendMessageW(
                                hwnd,
                                WM_NCLBUTTONDOWN,
                                Some(WPARAM(HTCAPTION as usize)),
                                Some(LPARAM(0)),
                            );
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) == 1 {
                let mut hand = false;
                with_host(hwnd, |rc| {
                    if let Ok(h) = rc.try_borrow() {
                        if let Some(ref mw) = h.mini_win {
                            hand = mw.mem.cursor_hand;
                        }
                    }
                });
                let cur = unsafe {
                    LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or_default()
                };
                unsafe { SetCursor(Some(cur)) };
                return LRESULT(1);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe { BeginPaint(hwnd, &mut ps) };
            with_host(hwnd, |rc| {
                let _ = paint_mini_window(rc, hwnd);
            });
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            with_host(hwnd, |rc| close_mini_player(rc, true));
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn paint_mini_window(rc: &Rc<RefCell<AppHost>>, hwnd: HWND) -> bool {
    let (action, hit_interactive) = {
        let Ok(mut host_ref) = rc.try_borrow_mut() else {
            return false;
        };
        let host = &mut *host_ref;
        let theme = host.effective_theme();
        let (Some(d2d), Some(mw)) = (host.d2d.as_mut(), host.mini_win.as_mut()) else {
            return false;
        };
        if mw.rt.is_none() {
            let mut cr = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut cr) };
            let cw = (cr.right - cr.left).max(1) as u32;
            let ch = (cr.bottom - cr.top).max(1) as u32;
            mw.rt = d2d.create_hwnd_target(hwnd, cw, ch, mw.dpi).ok();
        }
        let Some(rt) = mw.rt.clone() else {
            return false;
        };
        let rt_base: ID2D1RenderTarget = rt.cast().unwrap();

        let Ok(mut canvas) = D2dCanvas::new(rt_base, d2d, &mut mw.icons, &mut mw.art) else {
            return false;
        };
        unsafe {
            canvas.rt.BeginDraw();
            canvas.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        let (act, hit) = draw_mini_player(
            &mut canvas,
            &theme,
            &mut host.state,
            &mut mw.input,
            &mut mw.mem,
            mw.logical_w,
            mw.logical_h,
        );
        let end_res = unsafe { canvas.rt.EndDraw(None, None) };
        mw.input.left_pressed = false;
        mw.input.left_released = false;
        mw.input.double_clicked = false;
        mw.input.wheel_y = 0.0;
        let want_more = mw.mem.want_repaint;
        mw.mem.want_repaint = false;

        if end_res.is_err() {
            mw.rt = None;
            mw.icons.clear();
            mw.art.clear();
            mw.invalidate();
        } else if want_more {
            mw.invalidate();
        }
        host.sync_tray();
        host.update_live_timer();
        (act, hit)
    };

    if !matches!(action, UiAction::None) {
        execute_action(rc, action, hwnd);
    }
    hit_interactive
}

#[inline]
fn unpack_lparam_xy(lparam: LPARAM) -> (i16, i16) {
    let x = (lparam.0 & 0xFFFF) as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
    (x, y)
}
