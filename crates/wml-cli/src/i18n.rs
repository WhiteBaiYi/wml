use std::env;
use std::sync::atomic::{AtomicU8, Ordering};

use wml_core::cfg::{CommentLocale, LanguageSetting};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En,
    Zh,
}

impl From<Language> for CommentLocale {
    fn from(value: Language) -> Self {
        match value {
            Language::En => Self::En,
            Language::Zh => Self::Zh,
        }
    }
}

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(0); // 0 = En, 1 = Zh

pub fn set_language(lang: Language) {
    let v = match lang {
        Language::En => 0,
        Language::Zh => 1,
    };
    ACTIVE_LANG.store(v, Ordering::SeqCst);
}

pub fn current_language() -> Language {
    match ACTIVE_LANG.load(Ordering::Relaxed) {
        1 => Language::Zh,
        _ => Language::En,
    }
}

pub fn is_zh() -> bool {
    current_language() == Language::Zh
}

/// Zero-allocation bilingual text selector owned exclusively by `wml-cli`.
pub fn tr(en: &'static str, zh: &'static str) -> &'static str {
    if is_zh() {
        zh
    } else {
        en
    }
}

/// Resolves active CLI display language from priority:
/// 1. Explicit CLI `--lang`
/// 2. Explicit env override (`WML_LANG`)
/// 3. Persistent `config.language` (if not `Auto`)
/// 4. System locale (`LC_ALL` / `LANG` / Windows user locale)
pub fn resolve_language(
    cli_override: Option<LanguageSetting>,
    env_override: Option<LanguageSetting>,
    config_setting: LanguageSetting,
) -> Language {
    if let Some(setting) = cli_override {
        if let Some(resolved) = setting_to_explicit(setting) {
            return resolved;
        }
    }
    if let Some(setting) = env_override {
        if let Some(resolved) = setting_to_explicit(setting) {
            return resolved;
        }
    }
    if let Some(resolved) = setting_to_explicit(config_setting) {
        return resolved;
    }
    detect_system_language()
}

fn setting_to_explicit(setting: LanguageSetting) -> Option<Language> {
    match setting {
        LanguageSetting::Zh => Some(Language::Zh),
        LanguageSetting::En => Some(Language::En),
        LanguageSetting::Auto => None,
    }
}

pub fn detect_system_language() -> Language {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(val) = env::var(var) {
            let lower = val.to_ascii_lowercase();
            if lower.starts_with("zh") {
                return Language::Zh;
            }
            if lower.starts_with("en") {
                return Language::En;
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(locale) = detect_windows_locale() {
            if locale.to_ascii_lowercase().starts_with("zh") {
                return Language::Zh;
            }
        }
    }

    Language::En
}

#[cfg(target_os = "windows")]
fn detect_windows_locale() -> Option<String> {
    extern "system" {
        fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
    }
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if len > 1 {
        let slice = &buf[..(len as usize - 1)];
        return Some(String::from_utf16_lossy(slice));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_explicit_and_cli_language_overrides() {
        assert_eq!(
            resolve_language(Some(LanguageSetting::Zh), None, LanguageSetting::En),
            Language::Zh
        );
        assert_eq!(
            resolve_language(
                Some(LanguageSetting::En),
                Some(LanguageSetting::Zh),
                LanguageSetting::Zh
            ),
            Language::En
        );
        assert_eq!(
            resolve_language(None, Some(LanguageSetting::Zh), LanguageSetting::En),
            Language::Zh
        );
    }
}
