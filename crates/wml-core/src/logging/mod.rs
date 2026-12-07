pub mod bundle;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Local;
use tracing_subscriber::fmt::writer::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

use crate::error::{Result, WmlError};

struct SharedFileWriter {
    file: std::sync::Arc<Mutex<File>>,
}

impl std::io::Write for SharedFileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut guard) = self.file.lock() {
            guard.write(buf)
        } else {
            Ok(buf.len())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Ok(mut guard) = self.file.lock() {
            guard.flush()
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
struct SharedFileMakeWriter {
    file: std::sync::Arc<Mutex<File>>,
}

impl<'a> MakeWriter<'a> for SharedFileMakeWriter {
    type Writer = SharedFileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SharedFileWriter {
            file: self.file.clone(),
        }
    }
}

/// Active logging session context, keeping track of the session log file path.
#[derive(Debug, Clone)]
pub struct LogSession {
    pub session_log_path: PathBuf,
    pub logs_dir: PathBuf,
}

/// Initializes structured tracing to a session file and optionally to stderr.
pub fn init_logging(
    logs_dir: &Path,
    verbosity: u8,
    quiet: bool,
    no_color: bool,
) -> Result<LogSession> {
    let sessions_dir = logs_dir.join("sessions");
    fs::create_dir_all(&sessions_dir).map_err(|e| WmlError::io_path(&sessions_dir, e))?;

    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let session_log_path = sessions_dir.join(format!("wml-{stamp}.log"));
    let file = File::create(&session_log_path)
        .map_err(|e| WmlError::io_path(&session_log_path, e))?;
    let shared = std::sync::Arc::new(Mutex::new(file));

    let file_filter = EnvFilter::new("wml=debug,wml_core=debug,wml_cli=debug,warn");
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_writer(SharedFileMakeWriter { file: shared })
        .with_filter(file_filter);

    let stderr_directive = if quiet {
        "off"
    } else {
        match verbosity {
            0 => "wml=warn,wml_core=warn,wml_cli=warn",
            1 => "wml=info,wml_core=info,wml_cli=info",
            _ => "wml=debug,wml_core=debug,wml_cli=debug",
        }
    };
    let stderr_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(stderr_directive));
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_ansi(!no_color)
        .with_target(verbosity >= 2)
        .with_writer(std::io::stderr)
        .with_filter(stderr_filter);

    let _ = tracing_subscriber::registry()
        .with(file_layer)
        .with(stderr_layer)
        .try_init();

    Ok(LogSession {
        session_log_path,
        logs_dir: logs_dir.to_path_buf(),
    })
}
