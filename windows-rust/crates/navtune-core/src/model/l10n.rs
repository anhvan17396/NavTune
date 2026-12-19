use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLanguage {
    System,
    Vietnamese,
    English,
}

impl AppLanguage {
    pub const ALL: [AppLanguage; 3] = [AppLanguage::System, AppLanguage::Vietnamese, AppLanguage::English];

    pub fn code(self) -> &'static str {
        match self {
            AppLanguage::Vietnamese => "vi",
            AppLanguage::English => "en",
            AppLanguage::System => "system",
        }
    }

    pub fn parse(code: &str) -> Self {
        match code {
            "vi" => AppLanguage::Vietnamese,
            "en" => AppLanguage::English,
            _ => AppLanguage::System,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            AppLanguage::Vietnamese => "Tiếng Việt",
            AppLanguage::English => "English",
            AppLanguage::System => tr("Theo hệ thống", "System"),
        }
    }
}

static IS_VIETNAMESE: AtomicBool = AtomicBool::new(true);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub struct L10n;

impl L10n {
    pub fn is_vietnamese() -> bool {
        if !INITIALIZED.load(Ordering::Relaxed) {
            let vi = Self::resolve(AppLanguage::System);
            IS_VIETNAMESE.store(vi, Ordering::Relaxed);
            INITIALIZED.store(true, Ordering::Relaxed);
        }
        IS_VIETNAMESE.load(Ordering::Relaxed)
    }

    pub fn apply(language: AppLanguage) -> bool {
        let vi = Self::resolve(language);
        INITIALIZED.store(true, Ordering::Relaxed);
        let prev = IS_VIETNAMESE.swap(vi, Ordering::Relaxed);
        prev != vi
    }

    pub fn resolve(language: AppLanguage) -> bool {
        match language {
            AppLanguage::Vietnamese => true,
            AppLanguage::English => false,
            AppLanguage::System => system_prefers_vietnamese(),
        }
    }
}

#[inline]
pub fn tr<'a>(vi: &'a str, en: &'a str) -> &'a str {
    if L10n::is_vietnamese() { vi } else { en }
}

fn system_prefers_vietnamese() -> bool {
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len > 1 {
        let s = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
        if s.to_ascii_lowercase().starts_with("vi") {
            return true;
        }
    }
    // Also check HKCU\Control Panel\International\User Profile -> Languages (REG_MULTI_SZ)
    unsafe {
        let subkey: Vec<u16> = "Control Panel\\International\\User Profile\0".encode_utf16().collect();
        let value_name: Vec<u16> = "Languages\0".encode_utf16().collect();
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), Some(0), KEY_READ, &mut hkey).is_ok() {
            let mut size = 0u32;
            let ok = RegQueryValueExW(hkey, PCWSTR(value_name.as_ptr()), None, None, None, Some(&mut size)).is_ok();
            let mut result = false;
            if ok && size >= 4 && size <= 4096 {
                let mut raw = vec![0u8; size as usize];
                if RegQueryValueExW(
                    hkey,
                    PCWSTR(value_name.as_ptr()),
                    None,
                    None,
                    Some(raw.as_mut_ptr()),
                    Some(&mut size),
                )
                .is_ok()
                {
                    let u16s: Vec<u16> = raw
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    if let Some(first) = u16s.split(|&c| c == 0).next() {
                        let lang = String::from_utf16_lossy(first);
                        result = lang.to_ascii_lowercase().starts_with("vi");
                    }
                }
            }
            let _ = RegCloseKey(hkey);
            return result;
        }
    }
    false
}
