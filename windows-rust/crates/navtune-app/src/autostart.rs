use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use navtune_core::audio::com_audio::to_wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, GetStockObject, SetBkColor, SetTextColor,
    DEFAULT_GUI_FONT, HBRUSH, HFONT,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, ShellExecuteW,
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    MessageBoxW, PostMessageW, RegisterClassW, SendMessageW, SetWindowLongPtrW,
    TranslateMessage, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, ES_AUTOHSCROLL, GWLP_USERDATA, IDC_ARROW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION,
    MB_YESNO, MSG, SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_KEYDOWN, WM_SETFONT, WNDCLASSW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "NavTune";

pub struct AutoStart;

impl AutoStart {
    fn command() -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(format!("\"{}\" --background", exe.display()))
    }

    pub fn is_enabled() -> bool {
        unsafe {
            let subkey = to_wide(RUN_KEY);
            let name = to_wide(VALUE_NAME);
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
                return false;
            }
            let mut size = 0u32;
            let exists = RegQueryValueExW(hkey, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size)).is_ok()
                && size > 0;
            let _ = RegCloseKey(hkey);
            exists
        }
    }

    pub fn set(enabled: bool) {
        let Some(cmd) = Self::command() else { return };
        unsafe {
            let subkey = to_wide(RUN_KEY);
            let name = to_wide(VALUE_NAME);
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
                    let wide = to_wide(&cmd);
                    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                    let _ = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes));
                } else {
                    let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }

    pub fn refresh() {
        let Some(cmd) = Self::command() else { return };
        unsafe {
            let subkey = to_wide(RUN_KEY);
            let name = to_wide(VALUE_NAME);
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                KEY_READ | KEY_SET_VALUE,
                &mut hkey,
            )
            .is_ok()
            {
                let mut size = 0u32;
                if RegQueryValueExW(hkey, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size)).is_ok()
                    && size >= 2
                    && size <= 2048
                {
                    let mut buf = vec![0u8; size as usize];
                    if RegQueryValueExW(
                        hkey,
                        PCWSTR(name.as_ptr()),
                        None,
                        None,
                        Some(buf.as_mut_ptr()),
                        Some(&mut size),
                    )
                    .is_ok()
                    {
                        let u16s: Vec<u16> = buf
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect();
                        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
                        let current = String::from_utf16_lossy(&u16s[..end]);
                        if current != cmd {
                            let wide = to_wide(&cmd);
                            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                            let _ = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes));
                        }
                    }
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }
}

pub fn shell_open(target: &str) {
    let op = to_wide("open");
    let file = to_wide(target);
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn is_system_dark_theme() -> bool {
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = to_wide("AppsUseLightTheme");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
            return true;
        }
        let mut val = 0u32;
        let mut size = 4u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { val == 0 } else { true }
    }
}

pub fn trim_working_set() {
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn is_process_running(exe_name: &str) -> bool {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                if name.eq_ignore_ascii_case(exe_name) {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

pub fn open_json_dialog(owner: HWND, title: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let base: IFileDialog = windows::core::Interface::cast(&dialog).ok()?;
        let title_w = to_wide(title);
        let _ = base.SetTitle(PCWSTR(title_w.as_ptr()));
        let name_w = to_wide("JSON (*.json)");
        let spec_w = to_wide("*.json");
        let specs = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(name_w.as_ptr()),
            pszSpec: PCWSTR(spec_w.as_ptr()),
        }];
        let _ = base.SetFileTypes(&specs);
        if let Ok(opts) = base.GetOptions() {
            let _ = base.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        }
        if base.Show(Some(owner)).is_err() {
            return None;
        }
        let item = base.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const _));
        path
    }
}

pub fn save_json_dialog(owner: HWND, title: &str, default_name: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let base: IFileDialog = windows::core::Interface::cast(&dialog).ok()?;
        let title_w = to_wide(title);
        let _ = base.SetTitle(PCWSTR(title_w.as_ptr()));
        let fname_w = to_wide(default_name);
        let _ = base.SetFileName(PCWSTR(fname_w.as_ptr()));
        let ext_w = to_wide("json");
        let _ = base.SetDefaultExtension(PCWSTR(ext_w.as_ptr()));
        let name_w = to_wide("JSON (*.json)");
        let spec_w = to_wide("*.json");
        let specs = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(name_w.as_ptr()),
            pszSpec: PCWSTR(spec_w.as_ptr()),
        }];
        let _ = base.SetFileTypes(&specs);
        if let Ok(opts) = base.GetOptions() {
            let _ = base.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT);
        }
        if base.Show(Some(owner)).is_err() {
            return None;
        }
        let item = base.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const _));
        path
    }
}

pub fn confirm_dialog(owner: HWND, title: &str, message: &str) -> bool {
    let t = to_wide(title);
    let m = to_wide(message);
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(m.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}

// Native Win32 modal text prompt dialog (full Vietnamese IME support!)
struct PromptState {
    edit: HWND,
    dark: bool,
    bg_brush: HBRUSH,
    edit_brush: HBRUSH,
    done: bool,
    accepted: bool,
    result: String,
}

const ID_OK: usize = 1;
const ID_CANCEL: usize = 2;

pub fn prompt_text_dialog(
    owner: HWND,
    title: &str,
    message: &str,
    initial: &str,
    ok_label: &str,
    cancel_label: &str,
    dark: bool,
) -> Option<String> {
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    let cls_name = to_wide("NavTunePromptDlg");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };

    if !REGISTERED.swap(true, Ordering::SeqCst) {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(prompt_wnd_proc),
            hInstance: hinst.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };
    }

    let width = 420;
    let height = 186;
    let mut x = CW_USEDEFAULT;
    let mut y = CW_USEDEFAULT;
    let mut pr = RECT::default();
    if unsafe { GetWindowRect(owner, &mut pr) }.is_ok() {
        x = pr.left + (pr.right - pr.left - width) / 2;
        y = pr.top + (pr.bottom - pr.top - height) / 2;
    }

    let bg_color = if dark { 0x00261D19u32 } else { 0x00F6F5F3u32 }; // BGR
    let edit_color = if dark { 0x00342823u32 } else { 0x00FFFFFFu32 };
    let mut state = Box::new(PromptState {
        edit: HWND::default(),
        dark,
        bg_brush: unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(bg_color)) },
        edit_brush: unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(edit_color)) },
        done: false,
        accepted: false,
        result: String::new(),
    });
    let state_ptr: *mut PromptState = &mut *state;

    let title_w = to_wide(title);
    let dlg = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(hinst.into()),
            None,
        )
    }
    .ok()?;

    unsafe {
        SetWindowLongPtrW(dlg, GWLP_USERDATA, state_ptr as isize);
        let dark_val: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            dlg,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const c_void,
            4,
        );
    }

    let font_name = to_wide("Segoe UI");
    let font = unsafe {
        CreateFontW(
            -15,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            windows::Win32::Graphics::Gdi::FONT_CHARSET(1),
            windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_QUALITY(5),
            0,
            PCWSTR(font_name.as_ptr()),
        )
    };
    let use_font: HFONT = if font.is_invalid() {
        HFONT(unsafe { GetStockObject(DEFAULT_GUI_FONT) }.0)
    } else {
        font
    };

    let mut cr = RECT::default();
    let _ = unsafe { GetClientRect(dlg, &mut cr) };
    let cw = cr.right - cr.left;

    let static_cls = to_wide("STATIC");
    let edit_cls = to_wide("EDIT");
    let btn_cls = to_wide("BUTTON");
    let msg_w = to_wide(message);
    let init_w = to_wide(initial);
    let ok_w = to_wide(ok_label);
    let cancel_w = to_wide(cancel_label);

    unsafe {
        let lbl = CreateWindowExW(
            Default::default(),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR(msg_w.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            18,
            16,
            cw - 36,
            24,
            Some(dlg),
            None,
            Some(hinst.into()),
            None,
        );
        if let Ok(h) = lbl {
            SendMessageW(h, WM_SETFONT, Some(WPARAM(use_font.0 as usize)), Some(LPARAM(1)));
        }

        let edit = CreateWindowExW(
            Default::default(),
            PCWSTR(edit_cls.as_ptr()),
            PCWSTR(init_w.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            18,
            48,
            cw - 36,
            30,
            Some(dlg),
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        state.edit = edit;
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(use_font.0 as usize)), Some(LPARAM(1)));
        // Select all initial text
        SendMessageW(edit, 0x00B1 /* EM_SETSEL */, Some(WPARAM(0)), Some(LPARAM(-1)));

        let btn_cancel = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_cls.as_ptr()),
            PCWSTR(cancel_w.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
            cw - 18 - 88 - 10 - 88,
            98,
            88,
            32,
            Some(dlg),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(ID_CANCEL as *mut c_void)),
            Some(hinst.into()),
            None,
        );
        if let Ok(h) = btn_cancel {
            SendMessageW(h, WM_SETFONT, Some(WPARAM(use_font.0 as usize)), Some(LPARAM(1)));
        }

        let btn_ok = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_cls.as_ptr()),
            PCWSTR(ok_w.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            cw - 18 - 88,
            98,
            88,
            32,
            Some(dlg),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(ID_OK as *mut c_void)),
            Some(hinst.into()),
            None,
        );
        if let Ok(h) = btn_ok {
            SendMessageW(h, WM_SETFONT, Some(WPARAM(use_font.0 as usize)), Some(LPARAM(1)));
        }

        let _ = EnableWindow(owner, false);
        let _ = SetFocus(Some(edit));
    }

    let mut msg = MSG::default();
    while !state.done {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if !got.as_bool() {
            break;
        }
        if msg.message == WM_KEYDOWN {
            if msg.wParam.0 == 0x0D {
                // Enter
                unsafe {
                    let _ = PostMessageW(Some(dlg), WM_COMMAND, WPARAM(ID_OK), LPARAM(0));
                }
                continue;
            } else if msg.wParam.0 == 0x1B {
                // Escape
                unsafe {
                    let _ = PostMessageW(Some(dlg), WM_COMMAND, WPARAM(ID_CANCEL), LPARAM(0));
                }
                continue;
            }
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(dlg);
        let _ = SetFocus(Some(owner));
        if !font.is_invalid() {
            let _ = DeleteObject(font.into());
        }
        let _ = DeleteObject(state.bg_brush.into());
        let _ = DeleteObject(state.edit_brush.into());
    }

    if state.accepted {
        Some(state.result)
    } else {
        None
    }
}

unsafe extern "system" fn prompt_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PromptState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                if id == ID_OK {
                    let len = unsafe { GetWindowTextLengthW(st.edit) };
                    let mut buf = vec![0u16; (len + 1) as usize];
                    let got = unsafe { GetWindowTextW(st.edit, &mut buf) };
                    st.result = String::from_utf16_lossy(&buf[..got as usize]);
                    st.accepted = true;
                    st.done = true;
                    return LRESULT(0);
                } else if id == ID_CANCEL {
                    st.accepted = false;
                    st.done = true;
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                st.accepted = false;
                st.done = true;
                return LRESULT(0);
            }
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut c_void);
                let fg = if st.dark { 0x00FAF5F3u32 } else { 0x00271811u32 };
                let bg = if st.dark { 0x00261D19u32 } else { 0x00F6F5F3u32 };
                unsafe {
                    SetTextColor(hdc, windows::Win32::Foundation::COLORREF(fg));
                    SetBkColor(hdc, windows::Win32::Foundation::COLORREF(bg));
                }
                return LRESULT(st.bg_brush.0 as isize);
            }
            WM_CTLCOLOREDIT => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut c_void);
                let fg = if st.dark { 0x00FAF5F3u32 } else { 0x00271811u32 };
                let bg = if st.dark { 0x00342823u32 } else { 0x00FFFFFFu32 };
                unsafe {
                    SetTextColor(hdc, windows::Win32::Foundation::COLORREF(fg));
                    SetBkColor(hdc, windows::Win32::Foundation::COLORREF(bg));
                }
                return LRESULT(st.edit_brush.0 as isize);
            }
            WM_DESTROY => {
                st.done = true;
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
