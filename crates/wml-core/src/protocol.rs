use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::WmlError;

pub const PROTOCOL_SCHEMA_VERSION: u32 = 1;

/// Severity of a structured notice emitted alongside a response or event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    Info,
    Warning,
}

/// Structured, language-agnostic notice rendered by frontends (`wml-cli`, TUI, GUI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreNotice {
    pub level: NoticeLevel,
    pub code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

impl CoreNotice {
    pub fn info(code: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Info,
            code: code.into(),
            params: BTreeMap::new(),
        }
    }

    pub fn warn(code: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Warning,
            code: code.into(),
            params: BTreeMap::new(),
        }
    }

    pub fn with_param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }
}

/// Unified command response envelope returned by all 6 `wml-core` domain modules.
#[derive(Debug, Clone, Serialize)]
pub struct CoreResponse<T> {
    pub schema_version: u32,
    pub module: &'static str,
    pub action: &'static str,
    pub ok: bool,
    pub data: T,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<CoreNotice>,
}

impl<T> CoreResponse<T> {
    pub fn ok(module: &'static str, action: &'static str, data: T) -> Self {
        Self {
            schema_version: PROTOCOL_SCHEMA_VERSION,
            module,
            action,
            ok: true,
            data,
            notices: Vec::new(),
        }
    }

    pub fn with_notice(mut self, notice: CoreNotice) -> Self {
        self.notices.push(notice);
        self
    }

    pub fn with_notices(mut self, notices: impl IntoIterator<Item = CoreNotice>) -> Self {
        self.notices.extend(notices);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogStream {
    Stdout,
    Stderr,
}

/// Structured failure detail for a single file within a download batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadFailureDetail {
    pub label: String,
    pub url: String,
    pub attempts: u32,
    pub error: CoreError,
}

/// Structured, language-agnostic progress and runtime event stream pushed via [`crate::events::EventSink`].
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum CoreEvent {
    StageStarted {
        step: usize,
        total: usize,
        code: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
    TransferProgress {
        task_id: u64,
        label: String,
        downloaded_bytes: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_bytes: Option<u64>,
        speed_bps: u64,
        attempt: u32,
        max_attempts: u32,
        finished: bool,
    },
    BatchStarted {
        batch_id: u64,
        stage_kind: String,
        total_items: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_bytes: Option<u64>,
        concurrency: usize,
    },
    WorkerSlotUpdated {
        batch_id: u64,
        slot: usize,
        label: String,
        downloaded_bytes: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_bytes: Option<u64>,
        speed_bps: u64,
        attempt: u32,
        max_attempts: u32,
    },
    WorkerSlotCleared {
        batch_id: u64,
        slot: usize,
    },
    BatchProgress {
        batch_id: u64,
        completed_items: usize,
        total_items: usize,
        downloaded_bytes: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_bytes: Option<u64>,
        speed_bps: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        eta_secs: Option<u64>,
        failed_items: usize,
        retrying_items: usize,
    },
    BatchFinished {
        batch_id: u64,
        stage_kind: String,
        downloaded_items: usize,
        cached_items: usize,
        failed_items: usize,
        total_bytes: u64,
        elapsed_ms: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failures: Vec<DownloadFailureDetail>,
    },
    ItemCompleted {
        code: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
    Notice(CoreNotice),
    DeviceCodePrompt {
        verification_uri: String,
        user_code: String,
    },
    GameLogLine {
        stream: LogStream,
        line: String,
    },
    Finished {
        code: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
}

/// Stable machine-readable error codes emitted in [`CoreError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    IoError,
    NetworkError,
    HttpStatus,
    ChecksumMismatch,
    JsonError,
    ArchiveError,
    UnsafeArchivePath,
    VersionNotFound,
    InstanceNotFound,
    InstanceAlreadyExists,
    NoSelectedInstance,
    InvalidInstanceName,
    LoaderError,
    ModpackError,
    JavaNotFound,
    InvalidJava,
    AuthRequired,
    OwnershipNotVerified,
    ClientIdMissing,
    LaunchFailed,
    GameCrashed,
    ConfigError,
    AccountError,
    Cancelled,
}

/// Unified structured error payload serialized directly for `--json` and rendered into
/// localized messages & hints by frontends (`wml-cli`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreError {
    pub schema_version: u32,
    pub ok: bool,
    pub code: ErrorCode,
    pub exit_code: u8,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    pub detail: String,
}

impl CoreError {
    pub fn from_wml_error(err: &WmlError) -> Self {
        let mut params = BTreeMap::new();
        let code = match err {
            WmlError::IoPath { path, .. } => {
                params.insert("path".into(), path.display().to_string());
                ErrorCode::IoError
            }
            WmlError::Io(_) => ErrorCode::IoError,
            WmlError::Network { url, message } => {
                params.insert("url".into(), url.clone());
                params.insert("message".into(), message.clone());
                ErrorCode::NetworkError
            }
            WmlError::HttpStatus { url, status } => {
                params.insert("url".into(), url.clone());
                params.insert("status".into(), status.to_string());
                ErrorCode::HttpStatus
            }
            WmlError::ChecksumMismatch {
                path,
                expected,
                actual,
            } => {
                params.insert("path".into(), path.display().to_string());
                params.insert("expected".into(), expected.clone());
                params.insert("actual".into(), actual.clone());
                ErrorCode::ChecksumMismatch
            }
            WmlError::Json { context, .. } => {
                params.insert("context".into(), context.clone());
                ErrorCode::JsonError
            }
            WmlError::Archive { context, message } => {
                params.insert("context".into(), context.clone());
                params.insert("message".into(), message.clone());
                ErrorCode::ArchiveError
            }
            WmlError::UnsafeArchivePath { entry } => {
                params.insert("entry".into(), entry.clone());
                ErrorCode::UnsafeArchivePath
            }
            WmlError::VersionNotFound { version } => {
                params.insert("version".into(), version.clone());
                ErrorCode::VersionNotFound
            }
            WmlError::InstanceNotFound { name } => {
                params.insert("name".into(), name.clone());
                ErrorCode::InstanceNotFound
            }
            WmlError::InstanceAlreadyExists { name } => {
                params.insert("name".into(), name.clone());
                ErrorCode::InstanceAlreadyExists
            }
            WmlError::NoSelectedInstance => ErrorCode::NoSelectedInstance,
            WmlError::InvalidInstanceName { name, reason } => {
                params.insert("name".into(), name.clone());
                params.insert("reason".into(), reason.clone());
                ErrorCode::InvalidInstanceName
            }
            WmlError::Loader { loader, message } => {
                params.insert("loader".into(), loader.clone());
                params.insert("message".into(), message.clone());
                ErrorCode::LoaderError
            }
            WmlError::Modpack(msg) => {
                params.insert("message".into(), msg.clone());
                ErrorCode::ModpackError
            }
            WmlError::JavaNotFound => ErrorCode::JavaNotFound,
            WmlError::InvalidJava { path, reason } => {
                params.insert("path".into(), path.display().to_string());
                params.insert("reason".into(), reason.clone());
                ErrorCode::InvalidJava
            }
            WmlError::AuthenticationRequired => ErrorCode::AuthRequired,
            WmlError::OwnershipNotVerified { reason } => {
                params.insert("reason".into(), reason.clone());
                ErrorCode::OwnershipNotVerified
            }
            WmlError::ClientIdMissing => ErrorCode::ClientIdMissing,
            WmlError::Launch(msg) => {
                params.insert("message".into(), msg.clone());
                ErrorCode::LaunchFailed
            }
            WmlError::GameCrashed { code, bundle_path } => {
                params.insert("exit_code".into(), code.to_string());
                if let Some(p) = bundle_path {
                    params.insert("bundle_path".into(), p.display().to_string());
                }
                ErrorCode::GameCrashed
            }
            WmlError::Config(msg) => {
                params.insert("message".into(), msg.clone());
                ErrorCode::ConfigError
            }
            WmlError::Account(msg) => {
                params.insert("message".into(), msg.clone());
                ErrorCode::AccountError
            }
            WmlError::Cancelled => ErrorCode::Cancelled,
        };

        Self {
            schema_version: PROTOCOL_SCHEMA_VERSION,
            ok: false,
            code,
            exit_code: err.exit_code().clamp(1, 255) as u8,
            params,
            detail: err.to_string(),
        }
    }
}

impl From<&WmlError> for CoreError {
    fn from(value: &WmlError) -> Self {
        Self::from_wml_error(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_core_response_event_and_error_contracts() {
        let resp = CoreResponse::ok("inst", "list", serde_json::json!({ "count": 2 }))
            .with_notice(CoreNotice::info("using_default").with_param("instance", "demo"));
        let raw = serde_json::to_value(&resp).expect("serialize response");
        assert_eq!(raw["schema_version"], 1);
        assert_eq!(raw["module"], "inst");
        assert_eq!(raw["action"], "list");
        assert_eq!(raw["ok"], true);
        assert_eq!(raw["data"]["count"], 2);
        assert_eq!(raw["notices"][0]["code"], "using_default");
        assert_eq!(raw["notices"][0]["params"]["instance"], "demo");

        let evt = CoreEvent::StageStarted {
            step: 1,
            total: 5,
            code: "fetch_manifest".into(),
            params: BTreeMap::new(),
        };
        let evt_val = serde_json::to_value(&evt).expect("serialize event");
        assert_eq!(evt_val["event"], "stage_started");
        assert_eq!(evt_val["step"], 1);
        assert_eq!(evt_val["code"], "fetch_manifest");

        let cerr = CoreError::from(&WmlError::ClientIdMissing);
        let cerr_val = serde_json::to_value(&cerr).expect("serialize error");
        assert_eq!(cerr_val["schema_version"], 1);
        assert_eq!(cerr_val["ok"], false);
        assert_eq!(cerr_val["code"], "CLIENT_ID_MISSING");
        assert_eq!(cerr_val["exit_code"], 1);
    }
}
