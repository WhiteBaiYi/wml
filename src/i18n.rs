use std::env;
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU8, Ordering};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::error::{Result, WmlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En,
    Zh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguageSetting {
    #[default]
    Auto,
    Zh,
    En,
}

impl fmt::Display for LanguageSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Zh => write!(f, "zh"),
            Self::En => write!(f, "en"),
        }
    }
}

impl FromStr for LanguageSetting {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "zh" | "zh-cn" | "zh_cn" | "cn" | "chinese" => Ok(Self::Zh),
            "en" | "en-us" | "en_us" | "english" => Ok(Self::En),
            other => Err(WmlError::Config(format!(
                "Unknown language '{other}'; expected 'auto', 'zh', or 'en'"
            ))),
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

/// Zero-allocation bilingual text selector.
pub fn tr(en: &'static str, zh: &'static str) -> &'static str {
    if is_zh() {
        zh
    } else {
        en
    }
}

/// Resolves active language from priority:
/// 1. Explicit CLI `--lang`
/// 2. `WML_LANG` environment variable
/// 3. Persistent `config.language` (if not `Auto`)
/// 4. System locale (`sys_locale` / `LC_ALL` / `LANG`)
pub fn resolve_language(
    cli_override: Option<LanguageSetting>,
    config_setting: LanguageSetting,
) -> Language {
    if let Some(setting) = cli_override {
        if let Some(resolved) = setting_to_explicit(setting) {
            return resolved;
        }
    }

    if let Ok(env_val) = env::var("WML_LANG") {
        if let Ok(setting) = <LanguageSetting as FromStr>::from_str(&env_val) {
            if let Some(resolved) = setting_to_explicit(setting) {
                return resolved;
            }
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
    // SAFETY: `buf` is a valid writable UTF-16 buffer of length 85 (Windows LOCALE_NAME_MAX_LENGTH).
    let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if len > 1 {
        let slice = &buf[..(len as usize - 1)];
        return Some(String::from_utf16_lossy(slice));
    }
    None
}

/// Pre-scans raw argv for `--lang <value>` or `--lang=<value>` so `--help` and parse errors
/// are already localized before clap finishes parsing.
pub fn parse_lang_from_raw_args(raw_args: &[String]) -> Option<LanguageSetting> {
    let mut iter = raw_args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--lang" {
            if let Some(val) = iter.next() {
                if let Ok(s) = <LanguageSetting as FromStr>::from_str(val) {
                    return Some(s);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--lang=") {
            if let Ok(s) = <LanguageSetting as FromStr>::from_str(val) {
                return Some(s);
            }
        }
    }
    None
}

/// Pre-scans raw argv for `-d`/`--dir` so config language can be loaded even for `--help`.
pub fn parse_dir_from_raw_args(raw_args: &[String]) -> Option<std::path::PathBuf> {
    let mut iter = raw_args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "-d" || arg == "--dir" {
            if let Some(val) = iter.next() {
                return Some(std::path::PathBuf::from(val));
            }
        } else if let Some(val) = arg.strip_prefix("--dir=") {
            return Some(std::path::PathBuf::from(val));
        }
    }
    env::var_os("WML_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_explicit_and_cli_language_overrides() {
        assert_eq!(
            resolve_language(Some(LanguageSetting::Zh), LanguageSetting::En),
            Language::Zh
        );
        assert_eq!(
            resolve_language(Some(LanguageSetting::En), LanguageSetting::Zh),
            Language::En
        );
    }

    #[test]
    fn parses_lang_from_raw_argv() {
        let a1 = vec!["wml".into(), "--lang".into(), "zh".into(), "--help".into()];
        assert_eq!(parse_lang_from_raw_args(&a1), Some(LanguageSetting::Zh));
        let a2 = vec!["wml".into(), "--lang=en".into(), "i".into()];
        assert_eq!(parse_lang_from_raw_args(&a2), Some(LanguageSetting::En));
    }
}
