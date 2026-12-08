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

#[derive(Debug, Clone, serde::Serialize)]
pub struct LogEntry {
    pub kind: String,
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LogCleanReport {
    pub deleted_files: usize,
    pub freed_bytes: u64,
}

/// Lists recent launcher/game session logs and crash diagnostic bundles, newest first.
pub fn list_logs(logs_dir: &Path, limit: usize) -> Result<Vec<LogEntry>> {
    let mut entries = Vec::new();
    let dirs = [
        (logs_dir.join("sessions"), "session"),
        (logs_dir.to_path_buf(), "bundle"),
    ];
    for (dir, kind) in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            if kind == "bundle"
                && path.extension().and_then(|e| e.to_str()) != Some("zip")
            {
                continue;
            }
            let Ok(meta) = item.metadata() else {
                continue;
            };
            let modified_at: chrono::DateTime<chrono::Utc> = meta
                .modified()
                .map(Into::into)
                .unwrap_or_else(|_| chrono::Utc::now());
            let name = item.file_name().to_string_lossy().into_owned();
            entries.push(LogEntry {
                kind: kind.to_string(),
                name,
                path,
                size_bytes: meta.len(),
                modified_at,
            });
        }
    }
    entries.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    entries.truncate(limit.max(1));
    Ok(entries)
}

/// Deletes older session logs while preserving the newest `keep` session files.
pub fn clean_old_logs(logs_dir: &Path, keep: usize) -> Result<LogCleanReport> {
    let sessions_dir = logs_dir.join("sessions");
    if !sessions_dir.is_dir() {
        return Ok(LogCleanReport {
            deleted_files: 0,
            freed_bytes: 0,
        });
    }
    let mut files: Vec<(PathBuf, std::time::SystemTime, u64)> = Vec::new();
    for entry in fs::read_dir(&sessions_dir)
        .map_err(|e| WmlError::io_path(&sessions_dir, e))?
        .flatten()
    {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            files.push((p, mtime, meta.len()));
        }
    }
    files.sort_by(|a, b| b.1.cmp(&a.1));

    let mut deleted_files = 0usize;
    let mut freed_bytes = 0u64;
    for (p, _, size) in files.into_iter().skip(keep) {
        if fs::remove_file(&p).is_ok() {
            deleted_files += 1;
            freed_bytes += size;
        }
    }
    Ok(LogCleanReport {
        deleted_files,
        freed_bytes,
    })
}
