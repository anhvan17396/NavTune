use navtune_core::audio::MediaInfo;
use navtune_core::model::tr;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

#[derive(Default)]
pub struct LiveVideoMirror {
    thumb: isize,
    src_hwnd: HWND,
    src_is_browser: bool,
    src_is_youtube: bool,
}

impl LiveVideoMirror {
    pub fn clear(&mut self) {
        if self.thumb != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.thumb);
            }
            self.thumb = 0;
        }
        self.src_hwnd = HWND::default();
        self.src_is_browser = false;
        self.src_is_youtube = false;
    }

    /// Synchronizes the hardware-composited 60 FPS DWM thumbnail onto `dest_hwnd` inside `dest_rect`.
    /// Returns an optional status message if the source window is minimized or unavailable.
    pub fn sync(
        &mut self,
        dest_hwnd: HWND,
        dest_rect: RECT,
        media: Option<&MediaInfo>,
        crop_browser_chrome: bool,
    ) -> Option<String> {
        let candidate = find_media_window(media);
        let Some(cand) = candidate else {
            self.clear();
            return Some(
                tr(
                    "Chưa tìm thấy cửa sổ đang phát video.\nMở YouTube, Spotify hoặc trình phát video trên máy.",
                    "No active video window found yet.\nOpen YouTube, Spotify or a video player on your PC.",
                )
                .to_string(),
            );
        };

        if cand.minimized {
            self.clear();
            return Some(
                tr(
                    "Cửa sổ đang bị thu nhỏ dưới thanh tác vụ.\nHãy mở cửa sổ trình duyệt / trình phát lên để xem video 60fps.",
                    "The media window is minimized.\nRestore the browser or player window to mirror live 60fps video.",
                )
                .to_string(),
            );
        }

        if self.src_hwnd != cand.hwnd || self.thumb == 0 {
            self.clear();
            match unsafe { DwmRegisterThumbnail(dest_hwnd, cand.hwnd) } {
                Ok(h) if h != 0 => {
                    self.thumb = h;
                    self.src_hwnd = cand.hwnd;
                    self.src_is_browser = cand.is_browser;
                    self.src_is_youtube = cand.is_youtube;
                }
                _ => {
                    return Some(
                        tr(
                            "Không thể phản chiếu cửa sổ này.",
                            "Unable to mirror this window.",
                        )
                        .to_string(),
                    );
                }
            }
        }

        let Ok(src_sz) = (unsafe { DwmQueryThumbnailSourceSize(self.thumb) }) else {
            self.clear();
            return None;
        };
        if src_sz.cx <= 8 || src_sz.cy <= 8 {
            return None;
        }

        // Compute smart source crop (strips browser tabs + address bar cleanly when crop is ON)
        let (sx0, sy0, sx1, sy1) = if crop_browser_chrome && self.src_is_browser {
            let sw = src_sz.cx as f32;
            let sh = src_sz.cy as f32;
            if self.src_is_youtube {
                let top = (sh * 0.145).clamp(72.0, 175.0);
                let avail_h = (sh - top).max(120.0);
                // Preserve clean widescreen slice without bottom comments/progress clutter
                let crop_h = (avail_h * 0.84).min(sw * 9.0 / 16.0).max(120.0);
                (0, top.round() as i32, src_sz.cx, (top + crop_h).min(sh).round() as i32)
            } else {
                let top = (sh * 0.10).clamp(56.0, 128.0);
                (0, top.round() as i32, src_sz.cx, src_sz.cy)
            }
        } else {
            (0, 0, src_sz.cx, src_sz.cy)
        };

        let crop_w = (sx1 - sx0).max(1) as f32;
        let crop_h = (sy1 - sy0).max(1) as f32;
        let dw = (dest_rect.right - dest_rect.left).max(1) as f32;
        let dh = (dest_rect.bottom - dest_rect.top).max(1) as f32;

        // Aspect-ratio fit centered inside dest_rect so video is never stretched
        let scale = (dw / crop_w).min(dh / crop_h);
        let fit_w = (crop_w * scale).round() as i32;
        let fit_h = (crop_h * scale).round() as i32;
        let ox = dest_rect.left + ((dw as i32 - fit_w) / 2);
        let oy = dest_rect.top + ((dh as i32 - fit_h) / 2);

        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: ox,
                top: oy,
                right: ox + fit_w,
                bottom: oy + fit_h,
            },
            rcSource: RECT {
                left: sx0,
                top: sy0,
                right: sx1,
                bottom: sy1,
            },
            opacity: 255,
            fVisible: BOOL(1),
            fSourceClientAreaOnly: BOOL(1),
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.thumb, &props);
        }
        None
    }
}

impl Drop for LiveVideoMirror {
    fn drop(&mut self) {
        self.clear();
    }
}

struct WindowCandidate {
    hwnd: HWND,
    score: i32,
    minimized: bool,
    is_browser: bool,
    is_youtube: bool,
}

struct EnumCtx {
    own_pid: u32,
    title_needle: String,
    source_lower: String,
    best: Option<WindowCandidate>,
}

fn find_media_window(media: Option<&MediaInfo>) -> Option<WindowCandidate> {
    let title_needle = media
        .map(|m| {
            m.title
                .chars()
                .take(18)
                .collect::<String>()
                .trim()
                .to_lowercase()
        })
        .unwrap_or_default();
    let source_lower = media
        .map(|m| m.source_id.to_lowercase())
        .unwrap_or_default();

    let mut ctx = EnumCtx {
        own_pid: unsafe { GetCurrentProcessId() },
        title_needle,
        source_lower,
        best: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.best.filter(|c| c.score >= 30)
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == ctx.own_pid {
        return BOOL(1);
    }

    let minimized = unsafe { IsIconic(hwnd) }.as_bool();
    if !minimized {
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
            return BOOL(1);
        }
        if (wr.right - wr.left) < 220 || (wr.bottom - wr.top) < 160 {
            return BOOL(1);
        }
    }

    let mut title_buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut title_buf) } as usize;
    if len == 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&title_buf[..len]);
    let title_lower = title.to_lowercase();

    let exe = process_basename(pid).unwrap_or_default().to_lowercase();
    let is_browser = matches!(
        exe.as_str(),
        "chrome.exe" | "msedge.exe" | "brave.exe" | "firefox.exe" | "opera.exe" | "browser.exe" | "vivaldi.exe"
    );
    let is_player = matches!(
        exe.as_str(),
        "vlc.exe" | "mpv.exe" | "potplayermini64.exe" | "potplayermini.exe" | "mpc-hc64.exe" | "spotify.exe" | "applemusic.exe"
    );
    let is_youtube = title_lower.contains("youtube");

    let mut score = 0i32;
    if ctx.title_needle.len() >= 4 && title_lower.contains(&ctx.title_needle) {
        score += 120;
    }
    if !ctx.source_lower.is_empty() && !exe.is_empty() {
        let stem = exe.trim_end_matches(".exe");
        if ctx.source_lower.contains(&exe) || ctx.source_lower.contains(stem) {
            score += 45;
        }
    }
    if is_youtube
        || title_lower.contains("twitch")
        || title_lower.contains("netflix")
        || title_lower.contains("bilibili")
        || title_lower.contains("tiktok")
        || title_lower.contains("zing mp3")
        || title_lower.contains("spotify")
    {
        score += 25;
    }
    if is_player {
        score += 20;
    }
    if minimized {
        score -= 35;
    }

    if score > ctx.best.as_ref().map(|b| b.score).unwrap_or(-999) {
        ctx.best = Some(WindowCandidate {
            hwnd,
            score,
            minimized,
            is_browser,
            is_youtube,
        });
    }
    BOOL(1)
}

fn process_basename(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok()
    };
    unsafe {
        let _ = CloseHandle(h);
    }
    if !ok || len == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit('\\').next().map(|s| s.to_string())
}
