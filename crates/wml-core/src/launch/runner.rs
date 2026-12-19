use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::SystemTime;

use chrono::Local;
use tokio::fs::File;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::{error, info};

use crate::config::StoragePaths;
use crate::error::{Result, WmlError};
use crate::events::{params_from, CoreEvent, EventSink, EventSinkExt, LogStream};
use crate::launch::args::LaunchPlan;
use crate::launch::java::JavaRuntime;
use crate::logging::bundle::{create_error_bundle, BundleInput};
use crate::logging::LogSession;
use crate::minecraft::Instance;

pub struct RunOptions<'a> {
    pub instance: &'a Instance,
    pub java: &'a JavaRuntime,
    pub plan: &'a LaunchPlan,
    pub paths: &'a StoragePaths,
    pub log_session: &'a LogSession,
    pub with_log: bool,
    pub sink: &'a dyn EventSink,
}

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub exit_code: i32,
    pub stdout_log: PathBuf,
    pub stderr_log: PathBuf,
}

/// Spawns Minecraft directly via `tokio::process::Command` without generating shell scripts.
/// Always captures game stdout/stderr to session files, optionally streaming live to terminal
/// when `with_log` is enabled, and creates a compressed error bundle on crash / non-zero exit.
pub async fn run_minecraft(opts: &RunOptions<'_>) -> Result<RunOutcome> {
    run_minecraft_with_stop(opts, None).await
}

/// Same as [`run_minecraft`], accepting an optional oneshot stop signal so desktop frontends
/// can cleanly terminate a running Minecraft process without producing a false crash bundle.
pub async fn run_minecraft_with_stop(
    opts: &RunOptions<'_>,
    mut stop_rx: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Result<RunOutcome> {
    fs::create_dir_all(&opts.plan.working_dir)
        .map_err(|e| WmlError::io_path(&opts.plan.working_dir, e))?;

    let sessions_dir = opts.paths.sessions_log_dir();
    fs::create_dir_all(&sessions_dir).map_err(|e| WmlError::io_path(&sessions_dir, e))?;

    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let safe_name: String = opts
        .instance
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stdout_log_path = sessions_dir.join(format!("game-{safe_name}-{stamp}-stdout.log"));
    let stderr_log_path = sessions_dir.join(format!("game-{safe_name}-{stamp}-stderr.log"));

    let full_args = opts.plan.full_args();
    let started_at = SystemTime::now();

    info!(
        instance = %opts.instance.name,
        java = %opts.java.path.display(),
        java_major = opts.java.major_version,
        working_dir = %opts.plan.working_dir.display(),
        with_log = opts.with_log,
        "spawning Minecraft process"
    );

    opts.sink.stage_with(
        0,
        0,
        "game_launching",
        params_from([
            ("instance", opts.instance.name.clone()),
            ("minecraft_version", opts.instance.minecraft_version.clone()),
            ("loader", opts.instance.loader.to_string()),
            ("java_major", opts.java.major_version.to_string()),
        ]),
    );

    let mut cmd = Command::new(&opts.java.path);
    cmd.args(&full_args)
        .current_dir(&opts.plan.working_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| {
            WmlError::Launch(format!(
                "failed to spawn Java at '{}': {e}",
                opts.java.path.display()
            ))
        })?;

    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let (tx, mut rx) = mpsc::unbounded_channel::<(LogStream, String)>();

    let stdout_path_clone = stdout_log_path.clone();
    let stdout_tx = if opts.with_log { Some(tx.clone()) } else { None };
    let stdout_task = tokio::spawn(async move {
        if let Some(stream) = child_stdout {
            let _ = pump_stream(stream, &stdout_path_clone, stdout_tx, LogStream::Stdout).await;
        }
    });

    let stderr_path_clone = stderr_log_path.clone();
    let stderr_tx = if opts.with_log { Some(tx) } else { drop(tx); None };
    let stderr_task = tokio::spawn(async move {
        if let Some(stream) = child_stderr {
            let _ = pump_stream(stream, &stderr_path_clone, stderr_tx, LogStream::Stderr).await;
        }
    });

    let mut stopped_by_user = false;
    let status = {
        let mut exit_status = None;
        loop {
            tokio::select! {
                res = child.wait(), if exit_status.is_none() => {
                    exit_status = Some(res.map_err(|e| WmlError::Launch(format!("failed waiting for Minecraft process: {e}")))?);
                }
                _ = async {
                    if let Some(rx_stop) = stop_rx.as_mut() {
                        let _ = rx_stop.await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                }, if !stopped_by_user && exit_status.is_none() => {
                    stopped_by_user = true;
                    info!(instance = %opts.instance.name, "stop requested by user; terminating Minecraft process");
                    let _ = child.start_kill();
                }
                maybe_line = rx.recv() => {
                    match maybe_line {
                        Some((stream, line)) => {
                            opts.sink.emit(CoreEvent::GameLogLine { stream, line });
                        }
                        None => {
                            if exit_status.is_some() {
                                break;
                            }
                        }
                    }
                }
            }
            if exit_status.is_some() && !opts.with_log {
                break;
            }
        }
        match exit_status {
            Some(s) => s,
            None => child
                .wait()
                .await
                .map_err(|e| WmlError::Launch(format!("failed waiting for Minecraft process: {e}")))?,
        }
    };

    let _ = stdout_task.await;
    let _ = stderr_task.await;
    while let Ok((stream, line)) = rx.try_recv() {
        opts.sink.emit(CoreEvent::GameLogLine { stream, line });
    }

    let exit_code = status.code().unwrap_or(-1);
    if !status.success() && !stopped_by_user {
        error!(
            instance = %opts.instance.name,
            exit_code,
            "Minecraft exited abnormally; packaging error log bundle"
        );
        let mut command_with_bin = Vec::with_capacity(full_args.len() + 1);
        command_with_bin.push(opts.java.path.display().to_string());
        command_with_bin.extend(full_args);

        let bundle_path = create_error_bundle(
            &opts.paths.logs_dir,
            None,
            &BundleInput {
                instance_name: Some(opts.instance.name.clone()),
                minecraft_version: Some(opts.instance.minecraft_version.clone()),
                loader: Some(opts.instance.loader.to_string()),
                java_path: Some(opts.java.path.clone()),
                java_version: Some(opts.java.raw_version.clone()),
                exit_code: Some(exit_code),
                error_message: Some(format!("Minecraft exited with code {exit_code}")),
                command_args: command_with_bin,
                launcher_log: Some(opts.log_session.session_log_path.clone()),
                game_stdout_log: Some(stdout_log_path.clone()),
                game_stderr_log: Some(stderr_log_path.clone()),
                game_dir: Some(opts.plan.working_dir.clone()),
                started_at: Some(started_at),
            },
        )
        .ok();

        return Err(WmlError::GameCrashed {
            code: exit_code,
            bundle_path,
        });
    }

    info!(instance = %opts.instance.name, "Minecraft exited cleanly");
    Ok(RunOutcome {
        exit_code,
        stdout_log: stdout_log_path,
        stderr_log: stderr_log_path,
    })
}

async fn pump_stream<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    dest_path: &PathBuf,
    tx: Option<mpsc::UnboundedSender<(LogStream, String)>>,
    stream_kind: LogStream,
) -> std::io::Result<()> {
    let mut file = File::create(dest_path).await?;
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        file.write_all(line.as_bytes()).await?;
        file.write_all(b"\n").await?;
        if let Some(sender) = &tx {
            let _ = sender.send((stream_kind, line));
        }
    }
    file.flush().await?;
    Ok(())
}
