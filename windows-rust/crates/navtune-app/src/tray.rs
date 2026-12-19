use std::ffi::c_void;

use navtune_core::audio::com_audio::to_wide;
use navtune_core::model::{tr, Preset};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIIF_INFO, NIIF_LARGE_ICON, NIF_ICON, NIF_INFO,
    NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICONDATAW_0, NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenuEx, HICON, ICONINFO, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};

pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 0x21;
pub const NIN_SELECT: u32 = 0x400;
pub const NIN_KEYSELECT: u32 = 0x401;
pub const NIN_BALLOONUSERCLICK: u32 = 0x405;
pub const WM_CONTEXTMENU_TRAY: u32 = 0x7B;

pub const MENU_OPEN: u32 = 1001;
pub const MENU_TOGGLE_ON: u32 = 1002;
pub const MENU_TOGGLE_BYPASS: u32 = 1003;
pub const MENU_TOGGLE_AUTO: u32 = 1004;
pub const MENU_QUIT: u32 = 1005;
pub const MENU_TOGGLE_MINI: u32 = 1006;
pub const MENU_PRESET_BASE: u32 = 2000;

pub struct TrayIcon {
    hwnd: HWND,
    icon_on: HICON,
    icon_off: HICON,
    added: bool,
    last_on: bool,
    last_tip: String,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, is_on: bool, tooltip: &str) -> Self {
        let size = tray_icon_size();
        let icon_on = create_brand_hicon(size, true);
        let icon_off = create_brand_hicon(size, false);
        let mut tray = Self {
            hwnd,
            icon_on,
            icon_off,
            added: false,
            last_on: is_on,
            last_tip: tooltip.to_string(),
        };
        tray.add();
        tray
    }

    pub fn add(&mut self) {
        let mut data = self.make_data(self.last_on, &self.last_tip);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
        if ok {
            data.Anonymous = NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
        }
        self.added = ok;
    }

    pub fn update(&mut self, is_on: bool, tooltip: &str) {
        if self.added && self.last_on == is_on && self.last_tip == tooltip {
            return;
        }
        self.last_on = is_on;
        self.last_tip = tooltip.to_string();
        let data = self.make_data(is_on, tooltip);
        if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
            self.add();
        }
    }

    pub fn show_balloon(&self, title: &str, text: &str) {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO | NIIF_LARGE_ICON,
            ..Default::default()
        };
        write_wstr(&mut data.szInfoTitle, title);
        write_wstr(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn bounds(&self) -> Option<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            guidItem: GUID::zeroed(),
        };
        unsafe { Shell_NotifyIconGetRect(&id).ok() }
    }

    pub fn show_context_menu(
        &self,
        is_on: bool,
        bypass: bool,
        auto_preset: bool,
        mini_open: bool,
        current_preset_id: &str,
        presets: &[Preset],
    ) -> Option<u32> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let sub = CreatePopupMenu().ok()?;

            let open_w = to_wide(tr("Mở NavTune", "Open NavTune"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN as usize, PCWSTR(open_w.as_ptr()));
            let _ = SetMenuDefaultItem(menu, 0, 1);

            let mini_w = to_wide(tr("Màn hình nhỏ phát nhạc", "Floating mini player"));
            let mini_flags = MF_STRING | if mini_open { MF_CHECKED } else { Default::default() };
            let _ = AppendMenuW(menu, mini_flags, MENU_TOGGLE_MINI as usize, PCWSTR(mini_w.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let on_w = to_wide(tr("Bật NavTune", "NavTune on"));
            let on_flags = MF_STRING | if is_on { MF_CHECKED } else { Default::default() };
            let _ = AppendMenuW(menu, on_flags, MENU_TOGGLE_ON as usize, PCWSTR(on_w.as_ptr()));

            let orig_w = to_wide(tr("Nghe bản gốc (so sánh)", "Original sound (compare)"));
            let mut orig_flags = MF_STRING;
            if bypass {
                orig_flags |= MF_CHECKED;
            }
            if !is_on {
                orig_flags |= MF_GRAYED;
            }
            let _ = AppendMenuW(menu, orig_flags, MENU_TOGGLE_BYPASS as usize, PCWSTR(orig_w.as_ptr()));

            for (idx, preset) in presets.iter().enumerate() {
                let label = to_wide(preset.display_name());
                let mut f = MF_STRING;
                if preset.id == current_preset_id {
                    f |= MF_CHECKED;
                }
                let _ = AppendMenuW(sub, f, (MENU_PRESET_BASE + idx as u32) as usize, PCWSTR(label.as_ptr()));
            }
            let preset_w = to_wide(tr("Preset", "Preset"));
            let mut p_flags = MF_POPUP;
            if !is_on {
                p_flags |= MF_GRAYED;
            }
            let _ = AppendMenuW(menu, p_flags, sub.0 as usize, PCWSTR(preset_w.as_ptr()));

            let auto_w = to_wide(tr("Tự chọn preset theo nội dung", "Auto preset by content"));
            let mut a_flags = MF_STRING;
            if auto_preset {
                a_flags |= MF_CHECKED;
            }
            if !is_on {
                a_flags |= MF_GRAYED;
            }
            let _ = AppendMenuW(menu, a_flags, MENU_TOGGLE_AUTO as usize, PCWSTR(auto_w.as_ptr()));

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let quit_w = to_wide(tr("Thoát NavTune", "Quit NavTune"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, PCWSTR(quit_w.as_ptr()));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN).0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            if cmd.0 > 0 { Some(cmd.0 as u32) } else { None }
        }
    }

    fn make_data(&self, is_on: bool, tooltip: &str) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: if is_on { self.icon_on } else { self.icon_off },
            ..Default::default()
        };
        write_wstr(&mut data.szTip, tooltip);
        data
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.added = false;
        }
        unsafe {
            if !self.icon_on.is_invalid() {
                let _ = DestroyIcon(self.icon_on);
            }
            if !self.icon_off.is_invalid() {
                let _ = DestroyIcon(self.icon_off);
            }
        }
    }
}

fn write_wstr(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    let mut encoded: Vec<u16> = text.encode_utf16().collect();
    if encoded.len() > max_chars && max_chars >= 2 {
        encoded.truncate(max_chars - 1);
        encoded.push('…' as u16);
    } else if encoded.len() > max_chars {
        encoded.truncate(max_chars);
    }
    dst[..encoded.len()].copy_from_slice(&encoded);
}

fn tray_icon_size() -> usize {
    unsafe {
        let dpi = GetDpiForSystem();
        let s = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
        (s as usize).clamp(16, 64)
    }
}

/// Pure-CPU 4x4 supersampled glossy aurora soundwave tray icon (zero Direct2D / GPU dependency!).
pub fn create_brand_hicon(size: usize, enabled: bool) -> HICON {
    let mut pixels = vec![0u8; size * size * 4];
    let s = size as f32;
    let radius = s * 0.255;
    let half = s * 0.5;

    let small = size <= 36;
    let bars: &[f32] = if small {
        &[0.36, 0.66, 0.44]
    } else {
        &[0.26, 0.54, 0.72, 0.48, 0.30]
    };
    let n = bars.len() as f32;
    let bar_w = s * if small { 0.145 } else { 0.098 };
    let gap = s * if small { 0.105 } else { 0.068 };
    let total_w = n * bar_w + (n - 1.0) * gap;
    let start_x = (s - total_w) * 0.5;
    let cy = s * 0.51;

    // 4x4 supersampling for razor-sharp small & HiDPI tray icons
    for y in 0..size {
        for x in 0..size {
            let mut ar = 0.0f32;
            let mut ag = 0.0f32;
            let mut ab = 0.0f32;
            let mut aa = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.25;
                    // Outer squircle SDF
                    let qx = (px - half).abs() - (half - radius);
                    let qy = (py - half).abs() - (half - radius);
                    let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                    if dist > 0.0 {
                        continue;
                    }

                    // Multi-stop aurora gradient (#06D6F0 -> #4F46E5 -> #A834EB -> #EC4899)
                    let nx = px / s;
                    let ny = py / s;
                    let t = (nx * 0.56 + ny * 0.68 - 0.12).clamp(0.0, 1.0);
                    let (mut r, mut g, mut b) = if enabled {
                        if t < 0.42 {
                            let u = t / 0.42;
                            (lerp(6.0, 79.0, u), lerp(214.0, 70.0, u), lerp(240.0, 229.0, u))
                        } else if t < 0.78 {
                            let u = (t - 0.42) / 0.36;
                            (lerp(79.0, 168.0, u), lerp(70.0, 52.0, u), lerp(229.0, 235.0, u))
                        } else {
                            let u = (t - 0.78) / 0.22;
                            (lerp(168.0, 236.0, u), lerp(52.0, 72.0, u), lerp(235.0, 153.0, u))
                        }
                    } else {
                        let v = lerp(122.0, 68.0, t);
                        (v, v + 4.0, v + 18.0)
                    };

                    // Top-left glossy specular sheen
                    if enabled {
                        let spec_d = ((nx - 0.24) / 0.58).hypot((ny - 0.14) / 0.46);
                        let spec = (1.0 - spec_d).clamp(0.0, 1.0).powi(2) * 0.32;
                        r = lerp(r, 255.0, spec);
                        g = lerp(g, 255.0, spec);
                        b = lerp(b, 255.0, spec);
                    }

                    // Crisp 1px inner translucent glass rim
                    if dist > -1.25 {
                        let rim = if enabled { 0.28 } else { 0.14 };
                        r = lerp(r, 255.0, rim);
                        g = lerp(g, 255.0, rim);
                        b = lerp(b, 255.0, rim);
                    }

                    // Sculpted harmonic soundwave pill bars (capsule SDF)
                    let pill_r = bar_w * 0.5;
                    for (i, &ratio) in bars.iter().enumerate() {
                        let bh = s * ratio;
                        let bx_c = start_x + i as f32 * (bar_w + gap) + pill_r;
                        let half_h = (bh * 0.5 - pill_r).max(0.0);
                        // Subtle dark drop shadow
                        let sh_dy = (py - (cy + s * 0.03)).abs() - half_h;
                        let sh_d = (px - bx_c).hypot(sh_dy.max(0.0)) - pill_r;
                        if sh_d <= 0.0 {
                            r = lerp(r, 12.0, 0.26);
                            g = lerp(g, 10.0, 0.26);
                            b = lerp(b, 42.0, 0.26);
                        }
                        // Crisp white-to-ice pill
                        let p_dy = (py - cy).abs() - half_h;
                        let p_d = (px - bx_c).hypot(p_dy.max(0.0)) - pill_r;
                        if p_d <= 0.0 {
                            let bt = ((py - (cy - bh * 0.5)) / bh.max(1.0)).clamp(0.0, 1.0);
                            r = lerp(255.0, 224.0, bt);
                            g = lerp(255.0, 242.0, bt);
                            b = 255.0;
                        }
                    }

                    ar += r;
                    ag += g;
                    ab += b;
                    aa += 1.0;
                }
            }
            let idx = (y * size + x) * 4;
            if aa > 0.0 {
                pixels[idx] = (ab / aa).clamp(0.0, 255.0) as u8;
                pixels[idx + 1] = (ag / aa).clamp(0.0, 255.0) as u8;
                pixels[idx + 2] = (ar / aa).clamp(0.0, 255.0) as u8;
                pixels[idx + 3] = ((aa / 16.0) * 255.0).clamp(0.0, 255.0) as u8;
            }
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(Some(HDC::default()), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .unwrap_or_default();
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        }
        let mask_stride = ((size + 15) / 16) * 2;
        let mask_bits = vec![0u8; mask_stride * size];
        let mask_bmp = CreateBitmap(size as i32, size as i32, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        icon
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
