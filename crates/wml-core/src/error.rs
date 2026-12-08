use std::path::PathBuf;
use thiserror::Error;

use crate::protocol::CoreError;

pub type Result<T> = std::result::Result<T, WmlError>;

#[derive(Debug, Error)]
pub enum WmlError {
    #[error("I/O error at '{path}': {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Network request failed for '{url}': {message}")]
    Network { url: String, message: String },

    #[error("HTTP {status} while requesting '{url}'")]
    HttpStatus { url: String, status: u16 },

    #[error("Checksum mismatch for '{path}': expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("JSON parse/serialize error ({context}): {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("Archive error ({context}): {message}")]
    Archive { context: String, message: String },

    #[error("Unsafe archive entry path rejected: '{entry}'")]
    UnsafeArchivePath { entry: String },

    #[error("Version '{version}' was not found in the manifest")]
    VersionNotFound { version: String },

    #[error("Instance '{name}' does not exist")]
    InstanceNotFound { name: String },

    #[error("Instance '{name}' already exists")]
    InstanceAlreadyExists { name: String },

    #[error("No default instance is selected")]
    NoSelectedInstance,

    #[error("Invalid instance name '{name}': {reason}")]
    InvalidInstanceName { name: String, reason: String },

    #[error("Mod loader '{loader}' error: {message}")]
    Loader { loader: String, message: String },

    #[error("Modpack error: {0}")]
    Modpack(String),

    #[error("Java runtime not found")]
    JavaNotFound,

    #[error("Invalid Java runtime at '{path}': {reason}")]
    InvalidJava { path: PathBuf, reason: String },

    #[error("Authentication required: sign in with a verified account that owns the game")]
    AuthenticationRequired,

    #[error("Game ownership verification failed: {reason}")]
    OwnershipNotVerified { reason: String },

    #[error("Microsoft OAuth2 Client ID is not configured")]
    ClientIdMissing,

    #[error("Failed to launch game: {0}")]
    Launch(String),

    #[error("Game exited abnormally with code {code}")]
    GameCrashed {
        code: i32,
        bundle_path: Option<PathBuf>,
    },

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Account error: {0}")]
    Account(String),

    #[error("Operation cancelled by user")]
    Cancelled,
}

impl WmlError {
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::IoPath {
            path: path.into(),
            source,
        }
    }

    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }

    /// Exit code following clig.dev conventions (1 for general runtime errors, 130 for cancelled).
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Cancelled => 130,
            _ => 1,
        }
    }

    /// Converts this error into a language-agnostic structured [`CoreError`].
    pub fn to_core_error(&self) -> CoreError {
        CoreError::from_wml_error(self)
    }
}
