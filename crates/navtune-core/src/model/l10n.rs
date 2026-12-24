use std::sync::atomic::{AtomicBool, Ordering};

use objc2_foundation::NSLocale;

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
    NSLocale::preferredLanguages().firstObject().is_some_and(|language| language.to_string().starts_with("vi"))
}
