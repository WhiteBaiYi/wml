use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, Utc};
use serde::Serialize;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{Result, WmlError};

#[derive(Debug, Clone, Serialize)]
pub struct ErrorBundleSummary {
    pub schema_version: u32,
    pub created_at_utc: DateTime<Utc>,
    pub wml_version: String,
    pub os: String,
    pub arch: String,
    pub instance_name: Option<String>,
    pub minecraft_version: Option<String>,
    pub loader: Option<String>,
    pub java_path: Option<String>,
    pub java_version: Option<String>,
    pub exit_code: Option<i32>,
    pub error_message: Option<String>,
    pub redacted_command: Vec<String>,
}

#[derive(Debug, Default)]
pub struct BundleInput {
    pub instance_name: Option<String>,
    pub minecraft_version: Option<String>,
    pub loader: Option<String>,
    pub java_path: Option<PathBuf>,
    pub java_version: Option<String>,
    pub exit_code: Option<i32>,
    pub error_message: Option<String>,
    pub command_args: Vec<String>,
    pub launcher_log: Option<PathBuf>,
    pub game_stdout_log: Option<PathBuf>,
    pub game_stderr_log: Option<PathBuf>,
    pub game_dir: Option<PathBuf>,
    pub started_at: Option<SystemTime>,
}

/// Redacts sensitive flags such as `--accessToken` or proxy credentials from launch args.
pub fn redact_sensitive_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut mask_next = false;
    for arg in args {
        if mask_next {
            out.push("[REDACTED]".to_string());
            mask_next = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if lower == "--accesstoken" || lower == "--proxypass" || lower == "--token" {
            out.push(arg.clone());
            mask_next = true;
        } else if lower.starts_with("--accesstoken=") || lower.starts_with("--proxypass=") {
            if let Some((k, _)) = arg.split_once('=') {
                out.push(format!("{k}=[REDACTED]"));
            } else {
                out.push("[REDACTED]".to_string());
            }
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// Creates a standardized, compressed `.zip` diagnostic bundle for error reporting.
pub fn create_error_bundle(
    logs_dir: &Path,
    output_override: Option<&Path>,
    input: &BundleInput,
) -> Result<PathBuf> {
    fs::create_dir_all(logs_dir).map_err(|e| WmlError::io_path(logs_dir, e))?;

    let bundle_path = if let Some(custom) = output_override {
        if let Some(parent) = custom.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
            }
        }
        custom.to_path_buf()
    } else {
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        logs_dir.join(format!("wml-error-{stamp}.zip"))
    };

    let summary = ErrorBundleSummary {
        schema_version: 1,
        created_at_utc: Utc::now(),
        wml_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        instance_name: input.instance_name.clone(),
        minecraft_version: input.minecraft_version.clone(),
        loader: input.loader.clone(),
        java_path: input.java_path.as_ref().map(|p| p.display().to_string()),
        java_version: input.java_version.clone(),
        exit_code: input.exit_code,
        error_message: input.error_message.clone(),
        redacted_command: redact_sensitive_args(&input.command_args),
    };

    let file = File::create(&bundle_path).map_err(|e| WmlError::io_path(&bundle_path, e))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6));

    let summary_json = serde_json::to_string_pretty(&summary)
        .map_err(|e| WmlError::json("serializing error bundle summary", e))?;
    write_zip_bytes(&mut zip, "summary.json", summary_json.as_bytes(), options)?;

    if let Some(launcher_log) = &input.launcher_log {
        if launcher_log.is_file() {
            let content = read_and_redact_text(launcher_log)?;
            write_zip_bytes(&mut zip, "wml.log", content.as_bytes(), options)?;
        }
    }

    if let Some(stdout_log) = &input.game_stdout_log {
        if stdout_log.is_file() {
            let content = read_and_redact_text(stdout_log)?;
            write_zip_bytes(&mut zip, "game-stdout.log", content.as_bytes(), options)?;
        }
    }

    if let Some(stderr_log) = &input.game_stderr_log {
        if stderr_log.is_file() {
            let content = read_and_redact_text(stderr_log)?;
            write_zip_bytes(&mut zip, "game-stderr.log", content.as_bytes(), options)?;
        }
    }

    if let Some(game_dir) = &input.game_dir {
        if let Some(crash_file) = find_latest_crash_report(game_dir, input.started_at) {
            let content = read_and_redact_text(&crash_file)?;
            write_zip_bytes(&mut zip, "crash-report.txt", content.as_bytes(), options)?;
        }
    }

    zip.finish().map_err(|e| WmlError::Archive {
        context: bundle_path.display().to_string(),
        message: e.to_string(),
    })?;

    Ok(bundle_path)
}

fn write_zip_bytes(
    zip: &mut ZipWriter<File>,
    name: &str,
    data: &[u8],
    options: SimpleFileOptions,
) -> Result<()> {
    zip.start_file(name, options).map_err(|e| WmlError::Archive {
        context: name.to_string(),
        message: e.to_string(),
    })?;
    zip.write_all(data)?;
    Ok(())
}

fn read_and_redact_text(path: &Path) -> Result<String> {
    let raw = fs::read(path).map_err(|e| WmlError::io_path(path, e))?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    // Redact any inline `--accessToken <token>` appearances in logs.
    let re = regex::Regex::new(r"(?i)(--accessToken\s+)(\S+)").ok();
    Ok(match re {
        Some(r) => r.replace_all(&text, "${1}[REDACTED]").into_owned(),
        None => text,
    })
}

fn find_latest_crash_report(game_dir: &Path, since: Option<SystemTime>) -> Option<PathBuf> {
    let crash_dir = game_dir.join("crash-reports");
    let entries = fs::read_dir(crash_dir).ok()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let modified = entry.metadata().ok()?.modified().ok()?;
        if let Some(min_time) = since {
            if modified < min_time {
                continue;
            }
        }
        match &best {
            Some((best_time, _)) if modified <= *best_time => {}
            _ => best = Some((modified, path)),
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::ZipArchive;

    #[test]
    fn redacts_access_token_arguments() {
        let args = vec![
            "--username".into(),
            "Steve".into(),
            "--accessToken".into(),
            "secret-jwt-123".into(),
            "--proxyPass=supersecret".into(),
        ];
        let redacted = redact_sensitive_args(&args);
        assert_eq!(redacted[3], "[REDACTED]");
        assert_eq!(redacted[4], "--proxyPass=[REDACTED]");
    }

    #[test]
    fn creates_standardized_compressed_error_bundle() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let wml_log = tmp.path().join("wml.log");
        let stdout_log = tmp.path().join("stdout.log");
        let game_dir = tmp.path().join("game");
        fs::create_dir_all(game_dir.join("crash-reports")).expect("mkdir");
        fs::write(&wml_log, "INFO launched with --accessToken topsecret123\n").expect("write");
        fs::write(&stdout_log, "Game starting...\n").expect("write");
        fs::write(
            game_dir.join("crash-reports").join("crash-latest.txt"),
            "---- Minecraft Crash Report ----\n",
        )
        .expect("write");

        let bundle = create_error_bundle(
            tmp.path(),
            None,
            &BundleInput {
                instance_name: Some("vanilla-1.21".into()),
                exit_code: Some(1),
                error_message: Some("Crash test".into()),
                command_args: vec!["--accessToken".into(), "xyz".into()],
                launcher_log: Some(wml_log),
                game_stdout_log: Some(stdout_log),
                game_dir: Some(game_dir),
                ..Default::default()
            },
        )
        .expect("bundle");

        assert!(bundle.is_file());
        let file = File::open(&bundle).expect("open zip");
        let mut archive = ZipArchive::new(file).expect("zip archive");
        let mut names = Vec::new();
        for i in 0..archive.len() {
            names.push(archive.by_index(i).expect("entry").name().to_string());
        }
        assert!(names.contains(&"summary.json".to_string()));
        assert!(names.contains(&"wml.log".to_string()));
        assert!(names.contains(&"game-stdout.log".to_string()));
        assert!(names.contains(&"crash-report.txt".to_string()));

        let mut log_entry = archive.by_name("wml.log").expect("wml.log");
        let mut log_text = String::new();
        std::io::Read::read_to_string(&mut log_entry, &mut log_text).expect("read");
        assert!(!log_text.contains("topsecret123"));
        assert!(log_text.contains("[REDACTED]"));
    }
}
