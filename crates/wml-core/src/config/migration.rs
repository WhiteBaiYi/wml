use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use tracing::info;

use crate::auth::{Account, AccountStore, CredentialBackend};
use crate::config::atomic::atomic_write_str;
use crate::config::{Config, DownloadSource, JavaConfig, LauncherState, StoragePaths};
use crate::error::{Result, WmlError};
use crate::i18n::{resolve_language, LanguageSetting};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LegacyConfigJson {
    language: LanguageSetting,
    selected_instance: Option<String>,
    data_dir: Option<PathBuf>,
    java_path: Option<PathBuf>,
    max_memory_mb: Option<u32>,
    min_memory_mb: Option<u32>,
    extra_jvm_args: Vec<String>,
    isolate_versions: Option<bool>,
    show_game_log: Option<bool>,
    max_concurrent_downloads: Option<usize>,
    window_width: Option<u32>,
    window_height: Option<u32>,
    fullscreen: Option<bool>,
    #[serde(default)]
    accounts: Vec<serde_json::Value>,
    selected_account: Option<String>,
    msa_client_id: Option<String>,
}

/// Summary of an automatic legacy `config.json` migration.
#[derive(Debug, Clone)]
pub struct MigrationReport {
    pub migrated_accounts: usize,
    pub discarded_unverified_accounts: usize,
    pub credential_backend: Option<CredentialBackend>,
    pub fallback_notice: Option<String>,
}

/// Detects a legacy v0.3 `config.json` when `config.toml` does not exist yet,
/// splits it atomically into `config.toml` + `state.json` + encrypted/keyring credentials,
/// and completely removes plaintext tokens from the legacy file once migration succeeds.
pub fn migrate_legacy_config_if_needed(
    base_paths: &StoragePaths,
    account_store: &AccountStore,
    cli_lang: Option<LanguageSetting>,
    env_lang: Option<LanguageSetting>,
) -> Result<Option<MigrationReport>> {
    let legacy_path = base_paths.legacy_config_file();
    let toml_path = base_paths.config_file();

    if !legacy_path.is_file() || toml_path.exists() {
        return Ok(None);
    }

    let raw_text = fs::read_to_string(&legacy_path).map_err(|e| WmlError::io_path(&legacy_path, e))?;
    let legacy: LegacyConfigJson = serde_json::from_str(&raw_text).map_err(|e| {
        WmlError::json(
            format!("reading legacy config '{}'", legacy_path.display()),
            e,
        )
    })?;

    let mut config = Config::default();
    config.language = legacy.language;
    config.data_dir = legacy.data_dir;
    config.download_source = DownloadSource::Official;
    if let Some(v) = legacy.max_memory_mb {
        config.max_memory_mb = v;
    }
    if let Some(v) = legacy.min_memory_mb {
        config.min_memory_mb = v;
    }
    config.extra_jvm_args = legacy.extra_jvm_args;
    if let Some(v) = legacy.isolate_versions {
        config.isolate_versions = v;
    }
    if let Some(v) = legacy.show_game_log {
        config.show_game_log = v;
    }
    if let Some(v) = legacy.max_concurrent_downloads {
        config.max_concurrent_downloads = if v == 0 { 16 } else { v };
    }
    config.window_width = legacy.window_width;
    config.window_height = legacy.window_height;
    if let Some(v) = legacy.fullscreen {
        config.fullscreen = v;
    }
    config.msa_client_id = legacy.msa_client_id;
    config.java = JavaConfig {
        selection: legacy
            .java_path
            .map(|p| p.display().to_string())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "auto".to_string()),
        auto_download: false,
    };
    config.normalize();

    let effective_lang = resolve_language(cli_lang, env_lang, config.language);

    // 1. Parse and filter verified official accounts (discarding any legacy unverified/offline entries)
    let mut verified_accounts = Vec::new();
    let mut discarded = 0usize;
    for raw_acc in legacy.accounts {
        match serde_json::from_value::<Account>(raw_acc) {
            Ok(acc)
                if acc.ownership_verified
                    && !acc.refresh_token.trim().is_empty()
                    && !acc.access_token.trim().is_empty()
                    && acc.access_token != "0"
                    && !acc.uuid.trim().is_empty() =>
            {
                verified_accounts.push(acc);
            }
            _ => {
                discarded += 1;
            }
        }
    }

    // 2. Migrate verified accounts into the secure AccountStore (OS keyring or AEAD vault)
    let mut last_backend = None;
    let mut fallback_notice = None;
    for acc in &verified_accounts {
        let outcome = account_store.save_account(acc)?;
        last_backend = Some(outcome.backend);
        if fallback_notice.is_none() {
            fallback_notice = outcome.first_fallback_notice;
        }
    }

    // 3. Persist state.json in the resolved data directory
    let resolved_paths = base_paths.clone().with_data_dir_override(config.data_dir.as_deref())?;
    let mut state = LauncherState::load(&resolved_paths.state_file())?;
    if state.selected_instance.is_none() {
        state.selected_instance = legacy.selected_instance;
    }
    if state.selected_account.is_none() {
        let valid_selected = legacy.selected_account.filter(|sel| {
            verified_accounts.iter().any(|a| &a.username == sel)
        });
        state.selected_account = valid_selected
            .or_else(|| verified_accounts.first().map(|a| a.username.clone()));
    }
    state.save(&resolved_paths.state_file())?;

    // 4. Write commented config.toml atomically
    config.save_with_comments(&toml_path, effective_lang)?;

    // 5. CRITICAL SECURITY STEP: remove plaintext credentials from the legacy location.
    // Write a token-free sanitized backup (`config.json.migrated`) and delete `config.json`
    // so zero plaintext tokens remain anywhere in config_dir or the game directory.
    let sanitized_backup = serde_json::json!({
        "migrated_to": "config.toml",
        "note": "Migrated to config.toml, state.json, and isolated encrypted credential storage. All sensitive tokens were scrubbed and removed from this directory.",
        "migrated_accounts": verified_accounts.len()
    });
    let backup_path = base_paths.config_dir.join("config.json.migrated");
    if let Ok(text) = serde_json::to_string_pretty(&sanitized_backup) {
        let _ = atomic_write_str(&backup_path, &text);
    }
    fs::remove_file(&legacy_path).map_err(|e| WmlError::io_path(&legacy_path, e))?;

    info!(
        migrated_accounts = verified_accounts.len(),
        discarded_unverified = discarded,
        "migrated legacy config.json to config.toml + state.json + secure credential store"
    );

    Ok(Some(MigrationReport {
        migrated_accounts: verified_accounts.len(),
        discarded_unverified_accounts: discarded,
        credential_backend: last_backend,
        fallback_notice,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    #[test]
    fn migrates_legacy_config_json_and_scrubs_all_plaintext_tokens() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let game_dir = tmp.path().join("game");
        let secrets_dir = tmp.path().join("os-secrets");
        fs::create_dir_all(&game_dir).expect("mkdir");

        let expires = (Utc::now() + Duration::hours(8)).to_rfc3339();
        let legacy_json = serde_json::json!({
            "language": "zh",
            "selected_instance": "1.21.4",
            "download_source": "bmclapi",
            "java_path": "/opt/jdk21/bin/java",
            "max_memory_mb": 4096,
            "isolate_versions": false,
            "selected_account": "Steve",
            "accounts": [
                {
                    "username": "Steve",
                    "uuid": "069a79f444e94726a5befca90e38aaf5",
                    "access_token": "eyJ.secret.access.token.value",
                    "refresh_token": "M.R3_BAY.secret.refresh.token.value",
                    "expires_at": expires,
                    "ownership_verified": true,
                    "xuid": "123456"
                },
                {
                    "username": "OfflinePlayer",
                    "uuid": "00000000000000000000000000000000",
                    "access_token": "0",
                    "refresh_token": "",
                    "expires_at": expires,
                    "ownership_verified": false
                }
            ]
        });
        fs::write(
            game_dir.join("config.json"),
            serde_json::to_string_pretty(&legacy_json).expect("json"),
        )
        .expect("write legacy");

        let mut paths = StoragePaths::resolve(Some(&game_dir)).expect("paths");
        paths.secrets_dir = secrets_dir.clone();
        let store = AccountStore::encrypted_file_only(secrets_dir);

        let report = migrate_legacy_config_if_needed(&paths, &store, None, None)
            .expect("migrate")
            .expect("should migrate");
        assert_eq!(report.migrated_accounts, 1);
        assert_eq!(report.discarded_unverified_accounts, 1);

        // Old config.json MUST be removed, and NO file inside game_dir may contain any plaintext token!
        assert!(!game_dir.join("config.json").exists());
        assert!(game_dir.join("config.toml").is_file());
        assert!(game_dir.join("state.json").is_file());

        for entry in walkdir::WalkDir::new(&game_dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                let raw = fs::read_to_string(entry.path()).unwrap_or_default();
                assert!(
                    !raw.contains("secret.access.token.value"),
                    "plaintext access_token leaked in {}",
                    entry.path().display()
                );
                assert!(
                    !raw.contains("secret.refresh.token.value"),
                    "plaintext refresh_token leaked in {}",
                    entry.path().display()
                );
            }
        }

        // Verify split values loaded properly
        let cfg = Config::load(&paths.config_file()).expect("load config.toml");
        assert_eq!(cfg.language, LanguageSetting::Zh);
        assert_eq!(cfg.max_memory_mb, 4096);
        assert!(!cfg.isolate_versions);
        assert_eq!(cfg.java.selection, "/opt/jdk21/bin/java");

        let state = LauncherState::load(&paths.state_file()).expect("load state.json");
        assert_eq!(state.selected_instance.as_deref(), Some("1.21.4"));
        assert_eq!(state.selected_account.as_deref(), Some("Steve"));

        let acc = store
            .active_account(state.selected_account.as_deref())
            .expect("load migrated account");
        assert_eq!(acc.username, "Steve");
        assert_eq!(acc.access_token, "eyJ.secret.access.token.value");
        assert_eq!(acc.refresh_token, "M.R3_BAY.secret.refresh.token.value");
    }
}
