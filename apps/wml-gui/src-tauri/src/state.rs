use std::collections::HashMap;
use std::env;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

use wml_core::auth::{
    refresh_microsoft_account, resolve_client_id, Account, AccountStore,
};
use wml_core::cfg::{
    migrate_legacy_config_if_needed, CommentLocale, Config, DownloadSource, EnvOverrides,
    GlobalCliOverrides, LanguageSetting, LauncherState, ResolvedConfig, StoragePaths,
};
use wml_core::download::{DownloadConfig, Downloader, MirrorConfig};
use wml_core::error::{Result, WmlError};
use wml_core::events::{CoreEvent, EventSink};
use wml_core::inst::InstanceRegistry;
use wml_core::log::{init_logging, LogSession};
use wml_core::protocol::CoreError;

const THROTTLE_INTERVAL: Duration = Duration::from_millis(80);

/// State of a currently running Minecraft process managed by the desktop GUI.
pub struct RunningGameHandle {
    pub instance_name: String,
    pub stop_tx: Option<oneshot::Sender<()>>,
    pub child_pid: Arc<AtomicU32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunningGameSnapshot {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameLifecycleEvent {
    pub state: String,
    pub instance: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CoreError>,
}

/// Shared Tauri application state wrapping `wml-core` storage, accounts, and active game handle.
pub struct GuiState {
    pub base_paths: StoragePaths,
    pub env: EnvOverrides,
    pub accounts: AccountStore,
    pub log_session: LogSession,
    pub running_game: Arc<AsyncMutex<Option<RunningGameHandle>>>,
    pub active_download_task: Arc<Mutex<Option<tokio::task::AbortHandle>>>,
    pub java_cache: Arc<Mutex<Option<Vec<wml_core::java::DiscoveredJava>>>>,
    pub write_lock: AsyncMutex<()>,
}

impl GuiState {
    pub fn initialize() -> Result<Self> {
        let env_overrides = EnvOverrides {
            lang: env::var("WML_LANG")
                .ok()
                .and_then(|v| LanguageSetting::from_str(&v).ok()),
            dir: env::var_os("WML_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            msa_client_id: env::var("WML_MSA_CLIENT_ID")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            curseforge_api_key: env::var("WML_CURSEFORGE_API_KEY")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            java: env::var("WML_JAVA")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            max_memory_mb: env::var("WML_MAX_MEMORY_MB")
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok()),
            no_color: env::var_os("NO_COLOR").is_some(),
            keyring_backend: env::var("WML_KEYRING_BACKEND")
                .ok()
                .filter(|v| !v.trim().is_empty()),
        };

        let base_paths = StoragePaths::resolve(env_overrides.dir.as_deref())?;
        let prefer_keyring = !matches!(
            env_overrides
                .keyring_backend
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref(),
            Some("file" | "vault" | "disabled" | "off" | "0")
        );
        let accounts = AccountStore::new(base_paths.secrets_dir.clone(), prefer_keyring);

        let _ = migrate_legacy_config_if_needed(&base_paths, &accounts, CommentLocale::Zh);
        let config = Config::load(&base_paths.config_file()).unwrap_or_default();
        let effective_paths = base_paths
            .clone()
            .with_data_dir_override(config.data_dir.as_deref())?;
        effective_paths.ensure_base_dirs()?;
        let log_session = init_logging(&effective_paths.logs_dir, 0, true, true)?;

        Ok(Self {
            base_paths,
            env: env_overrides,
            accounts,
            log_session,
            running_game: Arc::new(AsyncMutex::new(None)),
            active_download_task: Arc::new(Mutex::new(None)),
            java_cache: Arc::new(Mutex::new(None)),
            write_lock: AsyncMutex::new(()),
        })
    }

    pub fn load_config_and_paths(&self) -> Result<(Config, StoragePaths, ResolvedConfig)> {
        let config = Config::load(&self.base_paths.config_file())?;
        let paths = self
            .base_paths
            .clone()
            .with_data_dir_override(config.data_dir.as_deref())?;
        let resolved = ResolvedConfig::resolve(&GlobalCliOverrides::default(), &self.env, &config);
        Ok((config, paths, resolved))
    }

    pub fn load_state(&self, paths: &StoragePaths) -> Result<LauncherState> {
        LauncherState::load(&paths.state_file())
    }

    pub fn load_registry(&self, paths: &StoragePaths) -> Result<InstanceRegistry> {
        InstanceRegistry::load(&paths.instances_file())
    }

    pub fn mirror(&self) -> MirrorConfig {
        MirrorConfig::new(DownloadSource::Official)
    }

    pub fn downloader(&self, resolved: &ResolvedConfig) -> Result<Downloader> {
        Downloader::with_config(DownloadConfig {
            concurrency: resolved.max_concurrent_downloads,
            connect_timeout_secs: resolved.connect_timeout_secs,
            read_timeout_secs: resolved.read_timeout_secs,
            max_retries: resolved.download_retries as usize,
        })
    }

    pub fn comment_locale(&self, config: &Config) -> CommentLocale {
        match config.language {
            LanguageSetting::En => CommentLocale::En,
            LanguageSetting::Zh | LanguageSetting::Auto => CommentLocale::Zh,
        }
    }

    pub async fn ensure_valid_account(
        &self,
        config: &Config,
        state: &LauncherState,
    ) -> Result<Account> {
        let acc = self
            .accounts
            .active_account(state.selected_account.as_deref())?;
        if acc.is_token_valid() {
            return Ok(acc);
        }
        let client_id = resolve_client_id(
            config.msa_client_id.as_deref(),
            self.env.msa_client_id.as_deref(),
        )?;
        let refreshed = refresh_microsoft_account(&client_id, &acc.refresh_token).await?;
        let _ = self.accounts.save_account(&refreshed)?;
        Ok(refreshed)
    }

    pub async fn running_snapshot(&self) -> RunningGameSnapshot {
        let guard = self.running_game.lock().await;
        match guard.as_ref() {
            Some(h) => RunningGameSnapshot {
                running: true,
                instance: Some(h.instance_name.clone()),
            },
            None => RunningGameSnapshot {
                running: false,
                instance: None,
            },
        }
    }
}

/// [`EventSink`] implementation that forwards structured [`CoreEvent`]s to the Tauri frontend
/// over `"wml://core-event"`, throttling high-frequency byte updates to ~80ms per slot/batch.
pub struct TauriEventSink {
    app: AppHandle,
    last_emit: Mutex<HashMap<(u8, u64), Instant>>,
}

impl TauriEventSink {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            last_emit: Mutex::new(HashMap::new()),
        }
    }

    fn should_emit_throttled(&self, kind: u8, key: u64) -> bool {
        let now = Instant::now();
        let mut guard = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&prev) = guard.get(&(kind, key)) {
            if now.saturating_duration_since(prev) < THROTTLE_INTERVAL {
                return false;
            }
        }
        guard.insert((kind, key), now);
        true
    }
}

impl EventSink for TauriEventSink {
    fn emit(&self, event: CoreEvent) {
        let allow = match &event {
            CoreEvent::TransferProgress {
                task_id, finished, ..
            } => *finished || self.should_emit_throttled(1, *task_id),
            CoreEvent::WorkerSlotUpdated { batch_id, slot, .. } => {
                let key = (*batch_id << 8) | (*slot as u64 & 0xff);
                self.should_emit_throttled(2, key)
            }
            CoreEvent::BatchProgress {
                batch_id,
                completed_items,
                total_items,
                ..
            } => *completed_items >= *total_items || self.should_emit_throttled(3, *batch_id),
            _ => true,
        };
        if allow {
            let _ = self.app.emit("wml://core-event", &event);
        }
    }
}

pub fn to_core_err(err: WmlError) -> CoreError {
    CoreError::from(&err)
}
