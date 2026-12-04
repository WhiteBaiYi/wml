use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::auth::Account;
use crate::error::{Result, WmlError};
use crate::i18n::LanguageSetting;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadSource {
    #[default]
    Official,
}

impl fmt::Display for DownloadSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Official => write!(f, "official"),
        }
    }
}

impl FromStr for DownloadSource {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "official" | "mojang" => Ok(Self::Official),
            other => Err(WmlError::Config(format!(
                "Unknown download_source '{other}'; only 'official' is supported"
            ))),
        }
    }
}

fn deserialize_download_source<'de, D>(
    deserializer: D,
) -> std::result::Result<DownloadSource, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let _ = serde_json::Value::deserialize(deserializer)?;
    Ok(DownloadSource::Official)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Interface language (`auto`, `zh`, or `en`).
    pub language: LanguageSetting,
    /// Default instance launched when running bare `wml`.
    pub selected_instance: Option<String>,
    /// Optional persistent override for game data storage directory.
    pub data_dir: Option<PathBuf>,
    /// Download source (strictly `official`).
    #[serde(default, deserialize_with = "deserialize_download_source")]
    pub download_source: DownloadSource,
    /// Optional explicit Java executable path.
    pub java_path: Option<PathBuf>,
    /// Maximum JVM heap memory in MiB.
    pub max_memory_mb: u32,
    /// Minimum JVM heap memory in MiB.
    pub min_memory_mb: u32,
    /// Extra JVM arguments appended at launch.
    pub extra_jvm_args: Vec<String>,
    /// Whether instances isolate game files into `versions/<name>/` by default.
    pub isolate_versions: bool,
    /// Whether to stream live game stdout/stderr to the terminal by default.
    pub show_game_log: bool,
    /// Maximum concurrent downloads.
    pub max_concurrent_downloads: usize,
    /// Optional game window width.
    pub window_width: Option<u32>,
    /// Optional game window height.
    pub window_height: Option<u32>,
    /// Fullscreen flag.
    pub fullscreen: bool,
    /// Authenticated Microsoft accounts with verified game ownership.
    #[serde(default, deserialize_with = "deserialize_verified_accounts")]
    pub accounts: Vec<Account>,
    /// Active authenticated account username.
    pub selected_account: Option<String>,
    /// Azure Application (Client) ID for Microsoft OAuth2 sign-in.
    pub msa_client_id: Option<String>,
}

fn deserialize_verified_accounts<'de, D>(deserializer: D) -> std::result::Result<Vec<Account>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw_items = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let accounts = raw_items
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Account>(v).ok())
        .filter(|a| {
            a.ownership_verified
                && !a.refresh_token.trim().is_empty()
                && !a.access_token.trim().is_empty()
                && a.access_token != "0"
        })
        .collect();
    Ok(accounts)
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: LanguageSetting::Auto,
            selected_instance: None,
            data_dir: None,
            download_source: DownloadSource::Official,
            java_path: None,
            max_memory_mb: 2048,
            min_memory_mb: 512,
            extra_jvm_args: Vec::new(),
            isolate_versions: true,
            show_game_log: false,
            max_concurrent_downloads: 16,
            window_width: None,
            window_height: None,
            fullscreen: false,
            accounts: Vec::new(),
            selected_account: None,
            msa_client_id: None,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut cfg: Self = serde_json::from_str(&content)
            .map_err(|e| WmlError::json(format!("reading config '{}'", path.display()), e))?;

        // Retain only verified official accounts; discard any unverified legacy entries.
        cfg.accounts.retain(|a| {
            a.ownership_verified
                && !a.refresh_token.trim().is_empty()
                && !a.access_token.trim().is_empty()
                && a.access_token != "0"
        });
        if let Some(sel) = &cfg.selected_account {
            if !cfg.accounts.iter().any(|a| &a.username == sel) {
                cfg.selected_account = cfg.accounts.first().map(|a| a.username.clone());
            }
        }
        if cfg.max_concurrent_downloads == 0 {
            cfg.max_concurrent_downloads = 16;
        }
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| WmlError::json("serializing config", e))?;
        fs::write(path, content).map_err(|e| WmlError::io_path(path, e))?;
        Ok(())
    }

    /// Returns the currently selected verified account, or `AuthenticationRequired` if none exists.
    pub fn active_account(&self) -> Result<&Account> {
        if let Some(selected) = &self.selected_account {
            if let Some(acc) = self.accounts.iter().find(|a| &a.username == selected) {
                return Ok(acc);
            }
        }
        self.accounts
            .first()
            .ok_or(WmlError::AuthenticationRequired)
    }

    /// Inserts or updates a verified official account and selects it as active.
    pub fn upsert_account(&mut self, account: Account) {
        self.selected_account = Some(account.username.clone());
        if let Some(existing) = self
            .accounts
            .iter_mut()
            .find(|a| a.uuid == account.uuid || a.username == account.username)
        {
            *existing = account;
        } else {
            self.accounts.push(account);
        }
    }

    pub fn get_key(&self, key: &str) -> Result<String> {
        match key {
            "language" => Ok(self.language.to_string()),
            "selected_instance" => Ok(self.selected_instance.clone().unwrap_or_default()),
            "data_dir" => Ok(self
                .data_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()),
            "download_source" => Ok(self.download_source.to_string()),
            "java_path" => Ok(self
                .java_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()),
            "max_memory_mb" => Ok(self.max_memory_mb.to_string()),
            "min_memory_mb" => Ok(self.min_memory_mb.to_string()),
            "isolate_versions" => Ok(self.isolate_versions.to_string()),
            "show_game_log" => Ok(self.show_game_log.to_string()),
            "max_concurrent_downloads" => Ok(self.max_concurrent_downloads.to_string()),
            "window_width" => Ok(self
                .window_width
                .map(|v| v.to_string())
                .unwrap_or_default()),
            "window_height" => Ok(self
                .window_height
                .map(|v| v.to_string())
                .unwrap_or_default()),
            "fullscreen" => Ok(self.fullscreen.to_string()),
            "selected_account" => Ok(self.selected_account.clone().unwrap_or_default()),
            "msa_client_id" => Ok(self.msa_client_id.clone().unwrap_or_default()),
            other => Err(WmlError::Config(format!(
                "Unknown config key '{other}'. Valid keys: {}",
                Self::valid_keys().join(", ")
            ))),
        }
    }

    pub fn set_key(&mut self, key: &str, value: &str) -> Result<()> {
        let trimmed = value.trim();
        match key {
            "language" => {
                self.language = <LanguageSetting as FromStr>::from_str(trimmed)?;
            }
            "selected_instance" => {
                self.selected_instance = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            "data_dir" => {
                self.data_dir = if trimmed.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                };
            }
            "download_source" => {
                self.download_source = <DownloadSource as FromStr>::from_str(trimmed)?;
            }
            "java_path" => {
                self.java_path = if trimmed.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                };
            }
            "max_memory_mb" => {
                let v: u32 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!("max_memory_mb must be an integer, got '{trimmed}'"))
                })?;
                if v < 256 {
                    return Err(WmlError::Config("max_memory_mb must be at least 256".into()));
                }
                self.max_memory_mb = v;
            }
            "min_memory_mb" => {
                let v: u32 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!("min_memory_mb must be an integer, got '{trimmed}'"))
                })?;
                if v < 64 {
                    return Err(WmlError::Config("min_memory_mb must be at least 64".into()));
                }
                self.min_memory_mb = v;
            }
            "isolate_versions" => {
                self.isolate_versions = parse_bool(key, trimmed)?;
            }
            "show_game_log" => {
                self.show_game_log = parse_bool(key, trimmed)?;
            }
            "max_concurrent_downloads" => {
                let v: usize = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "max_concurrent_downloads must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=64).contains(&v) {
                    return Err(WmlError::Config(
                        "max_concurrent_downloads must be between 1 and 64".into(),
                    ));
                }
                self.max_concurrent_downloads = v;
            }
            "window_width" => {
                self.window_width = parse_opt_u32(key, trimmed)?;
            }
            "window_height" => {
                self.window_height = parse_opt_u32(key, trimmed)?;
            }
            "fullscreen" => {
                self.fullscreen = parse_bool(key, trimmed)?;
            }
            "selected_account" => {
                if self.accounts.iter().any(|a| a.username == trimmed) {
                    self.selected_account = Some(trimmed.to_string());
                } else {
                    return Err(WmlError::Account(format!(
                        "Authenticated account '{trimmed}' not found; sign in first with `wml account login`"
                    )));
                }
            }
            "msa_client_id" => {
                self.msa_client_id = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            other => {
                return Err(WmlError::Config(format!(
                    "Unknown config key '{other}'. Valid keys: {}",
                    Self::valid_keys().join(", ")
                )));
            }
        }
        Ok(())
    }

    pub fn valid_keys() -> &'static [&'static str] {
        &[
            "language",
            "selected_instance",
            "data_dir",
            "download_source",
            "java_path",
            "max_memory_mb",
            "min_memory_mb",
            "isolate_versions",
            "show_game_log",
            "max_concurrent_downloads",
            "window_width",
            "window_height",
            "fullscreen",
            "selected_account",
            "msa_client_id",
        ]
    }
}

fn parse_bool(key: &str, value: &str) -> Result<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(WmlError::Config(format!(
            "{key} must be a boolean (true/false), got '{value}'"
        ))),
    }
}

fn parse_opt_u32(key: &str, value: &str) -> Result<Option<u32>> {
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let parsed: u32 = value
        .parse()
        .map_err(|_| WmlError::Config(format!("{key} must be an integer, got '{value}'")))?;
    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_key_mutation() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("config.json");
        let mut cfg = Config::default();
        assert!(cfg.active_account().is_err());
        cfg.set_key("download_source", "official").expect("set");
        assert!(cfg.set_key("download_source", "bmclapi").is_err());
        cfg.set_key("max_memory_mb", "4096").expect("set");
        cfg.set_key("show_game_log", "true").expect("set");
        cfg.save(&path).expect("save");

        let loaded = Config::load(&path).expect("load");
        assert_eq!(loaded.download_source, DownloadSource::Official);
        assert_eq!(loaded.max_memory_mb, 4096);
        assert!(loaded.show_game_log);
        assert!(loaded.accounts.is_empty());
    }

    #[test]
    fn legacy_offline_config_entries_are_discarded_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("config.json");
        let legacy_json = r#"{
            "download_source": "bmclapi",
            "selected_account": "Player",
            "accounts": [
                {
                    "username": "Player",
                    "uuid": "00000000000000000000000000000000",
                    "kind": "offline",
                    "access_token": "0"
                }
            ]
        }"#;
        fs::write(&path, legacy_json).expect("write");

        let loaded = Config::load(&path).expect("load legacy config");
        assert_eq!(loaded.download_source, DownloadSource::Official);
        assert!(loaded.accounts.is_empty());
        assert!(loaded.selected_account.is_none());
        assert!(loaded.active_account().is_err());
    }
}
