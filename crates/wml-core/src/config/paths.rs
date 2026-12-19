use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::error::{Result, WmlError};

/// Resolved filesystem layout for WML across all operating systems.
///
/// Precedence:
/// 1. Explicit `--dir` CLI flag (or `WML_DIR` env var)
/// 2. Platform defaults:
///    - Windows: `<current_dir>/.wml`
///    - Linux / Unix: XDG Base Directory (`~/.config/wml`, `~/.local/share/wml`, `~/.cache/wml`, `~/.local/state/wml/logs`)
///    - macOS: standard Application Support / Caches / Logs directories
/// 3. Optional `data_dir` override inside `config.toml` (applied via `with_data_dir_override`).
///
/// **Security invariant**: `secrets_dir` ALWAYS resides in the OS user-private security directory
/// (`%LOCALAPPDATA%\wml\secrets` on Windows, `$XDG_DATA_HOME/wml/secrets` or `~/.local/share/wml/secrets`
/// on Linux, `~/Library/Application Support/wml/secrets` on macOS) and NEVER moves into `--dir`
/// or the game data directory.
#[derive(Debug, Clone)]
pub struct StoragePaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub secrets_dir: PathBuf,
    pub explicit_root: bool,
}

impl StoragePaths {
    /// Resolves storage directories according to CLI override and OS conventions.
    pub fn resolve(dir_override: Option<&Path>) -> Result<Self> {
        let secrets_dir = resolve_os_secrets_dir()?;

        if let Some(root) = dir_override {
            let root = expand_and_absolutize(root)?;
            return Ok(Self {
                config_dir: root.clone(),
                data_dir: root.clone(),
                cache_dir: root.join("cache"),
                logs_dir: root.join("logs"),
                secrets_dir,
                explicit_root: true,
            });
        }

        if cfg!(target_os = "windows") {
            let cwd = env::current_dir()?;
            let root = cwd.join(".wml");
            return Ok(Self {
                config_dir: root.clone(),
                data_dir: root.clone(),
                cache_dir: root.join("cache"),
                logs_dir: root.join("logs"),
                secrets_dir,
                explicit_root: false,
            });
        }

        if cfg!(target_os = "macos") {
            if let Some(proj) = ProjectDirs::from("io", "wml", "wml") {
                let config_dir = proj.config_dir().to_path_buf();
                let data_dir = proj.data_dir().to_path_buf();
                let cache_dir = proj.cache_dir().to_path_buf();
                let logs_dir = dirs_fallback_home()
                    .map(|h| h.join("Library").join("Logs").join("wml"))
                    .unwrap_or_else(|| data_dir.join("logs"));
                return Ok(Self {
                    config_dir,
                    data_dir,
                    cache_dir,
                    logs_dir,
                    secrets_dir,
                    explicit_root: false,
                });
            }
        }

        // Linux / BSD / other Unix: follow XDG Base Directory Specification strictly.
        let home = dirs_fallback_home().ok_or_else(|| {
            WmlError::Config("Unable to determine user home directory; specify `--dir`.".into())
        })?;

        let config_dir = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("wml");

        let data_dir = env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join("wml");

        let cache_dir = env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"))
            .join("wml");

        let logs_dir = env::var_os("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("state"))
            .join("wml")
            .join("logs");

        Ok(Self {
            config_dir,
            data_dir,
            cache_dir,
            logs_dir,
            secrets_dir,
            explicit_root: false,
        })
    }

    /// Applies persistent `data_dir` override from `config.toml` when no CLI `--dir` was passed.
    /// `secrets_dir` is intentionally untouched so credentials never move into game directories.
    pub fn with_data_dir_override(mut self, custom_data_dir: Option<&Path>) -> Result<Self> {
        if !self.explicit_root {
            if let Some(custom) = custom_data_dir {
                self.data_dir = expand_and_absolutize(custom)?;
            }
        }
        Ok(self)
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn legacy_config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }

    pub fn instances_file(&self) -> PathBuf {
        self.data_dir.join("instances.json")
    }

    pub fn runtimes_dir(&self) -> PathBuf {
        self.data_dir.join("runtimes")
    }

    pub fn skins_dir(&self) -> PathBuf {
        self.data_dir.join("skins")
    }

    pub fn skins_index_file(&self) -> PathBuf {
        self.skins_dir().join("skins.json")
    }

    pub fn accounts_index_file(&self) -> PathBuf {
        self.secrets_dir.join("accounts.json")
    }

    pub fn credentials_vault_file(&self) -> PathBuf {
        self.secrets_dir.join("credentials.enc")
    }

    pub fn vault_key_file(&self) -> PathBuf {
        self.secrets_dir.join("vault.key")
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.data_dir.join("versions")
    }

    pub fn libraries_dir(&self) -> PathBuf {
        self.data_dir.join("libraries")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.data_dir.join("assets")
    }

    pub fn asset_indexes_dir(&self) -> PathBuf {
        self.assets_dir().join("indexes")
    }

    pub fn asset_objects_dir(&self) -> PathBuf {
        self.assets_dir().join("objects")
    }

    pub fn asset_virtual_dir(&self) -> PathBuf {
        self.assets_dir().join("virtual")
    }

    pub fn asset_log_configs_dir(&self) -> PathBuf {
        self.assets_dir().join("log_configs")
    }

    pub fn version_dir(&self, name: &str) -> PathBuf {
        self.versions_dir().join(name)
    }

    pub fn sessions_log_dir(&self) -> PathBuf {
        self.logs_dir.join("sessions")
    }

    pub fn ensure_base_dirs(&self) -> Result<()> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.logs_dir,
            &self.sessions_log_dir(),
            &self.versions_dir(),
            &self.libraries_dir(),
            &self.assets_dir(),
            &self.runtimes_dir(),
        ] {
            fs::create_dir_all(dir).map_err(|e| WmlError::io_path(dir, e))?;
        }
        Ok(())
    }
}

/// Resolves the OS user-private directory for sensitive credential metadata & encrypted vault.
/// Never follows `--dir`, `WML_DIR`, `.\.wml`, or `config.data_dir`.
pub fn resolve_os_secrets_dir() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(local_app_data) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(local_app_data).join("wml").join("secrets"));
        }
        if let Some(base) = directories::BaseDirs::new() {
            return Ok(base.data_local_dir().join("wml").join("secrets"));
        }
        return Err(WmlError::Config(
            "Unable to determine %LOCALAPPDATA% for secure credential storage".into(),
        ));
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs_fallback_home() {
            return Ok(home
                .join("Library")
                .join("Application Support")
                .join("wml")
                .join("secrets"));
        }
        if let Some(proj) = ProjectDirs::from("io", "wml", "wml") {
            return Ok(proj.data_dir().join("secrets"));
        }
        return Err(WmlError::Config(
            "Unable to determine macOS Application Support directory for secure credential storage"
                .into(),
        ));
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg_data) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(xdg_data).join("wml").join("secrets"));
        }
        let home = dirs_fallback_home().ok_or_else(|| {
            WmlError::Config(
                "Unable to determine user home directory for secure credential storage".into(),
            )
        })?;
        Ok(home
            .join(".local")
            .join("share")
            .join("wml")
            .join("secrets"))
    }
}

fn dirs_fallback_home() -> Option<PathBuf> {
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home));
    }
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

pub fn expand_and_absolutize(input: &Path) -> Result<PathBuf> {
    let raw = input.to_string_lossy();
    let expanded = if raw == "~" {
        dirs_fallback_home().unwrap_or_else(|| input.to_path_buf())
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        match dirs_fallback_home() {
            Some(home) => home.join(rest),
            None => input.to_path_buf(),
        }
    } else {
        input.to_path_buf()
    };

    if expanded.is_absolute() {
        Ok(expanded)
    } else {
        Ok(env::current_dir()?.join(expanded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_dir_override_keeps_secrets_dir_isolated_outside_game_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::resolve(Some(tmp.path())).expect("resolve");
        assert!(paths.explicit_root);
        assert_eq!(paths.config_dir, tmp.path());
        assert_eq!(paths.data_dir, tmp.path());
        assert_eq!(paths.cache_dir, tmp.path().join("cache"));
        assert_eq!(paths.logs_dir, tmp.path().join("logs"));
        assert_eq!(paths.config_file(), tmp.path().join("config.toml"));
        assert_eq!(paths.state_file(), tmp.path().join("state.json"));
        assert!(
            !paths.secrets_dir.starts_with(tmp.path()),
            "secrets_dir ({}) must never reside inside --dir ({})",
            paths.secrets_dir.display(),
            tmp.path().display()
        );
    }

    #[test]
    fn default_paths_isolate_secrets_from_game_dir() {
        let paths = StoragePaths::resolve(None).expect("resolve");
        assert!(
            !paths.secrets_dir.starts_with(&paths.data_dir)
                || cfg!(not(target_os = "windows")),
            "on Windows, default ./.wml must never contain secrets_dir"
        );
        #[cfg(target_os = "windows")]
        {
            assert!(!paths.secrets_dir.starts_with(&paths.config_dir));
            assert!(paths.secrets_dir.ends_with(Path::new("wml").join("secrets")));
        }
    }

    #[test]
    fn custom_data_dir_ignored_when_explicit_cli_dir_is_set() {
        let tmp1 = tempfile::tempdir().expect("tempdir1");
        let tmp2 = tempfile::tempdir().expect("tempdir2");
        let paths = StoragePaths::resolve(Some(tmp1.path()))
            .expect("resolve")
            .with_data_dir_override(Some(tmp2.path()))
            .expect("override");
        assert_eq!(paths.data_dir, tmp1.path());
        assert!(!paths.secrets_dir.starts_with(tmp1.path()));
        assert!(!paths.secrets_dir.starts_with(tmp2.path()));
    }
}
