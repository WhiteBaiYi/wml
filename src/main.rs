use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use tracing::error;

use wml::cli::{
    contextual_help_command, current_raw_args, dispatch, render_command_help,
    resolve_subcommand_from_args, AppContext, Cli,
};
use wml::config::{Config, StoragePaths};
use wml::error::WmlError;
use wml::i18n::{
    is_zh, parse_dir_from_raw_args, parse_lang_from_raw_args, resolve_language, set_language,
    LanguageSetting,
};
use wml::logging::bundle::{create_error_bundle, BundleInput};
use wml::logging::init_logging;
use wml::minecraft::InstanceRegistry;

#[tokio::main]
async fn main() -> ExitCode {
    let raw_args = current_raw_args();

    // Initialize active language early so `--help` and CLI parse error hints are localized.
    let pre_lang = parse_lang_from_raw_args(&raw_args);
    let pre_dir = parse_dir_from_raw_args(&raw_args);
    let pre_cfg_lang = StoragePaths::resolve(pre_dir.as_deref())
        .ok()
        .and_then(|p| Config::load(&p.config_file()).ok())
        .map(|c| c.language)
        .unwrap_or(LanguageSetting::Auto);
    set_language(resolve_language(pre_lang, pre_cfg_lang));

    let cli = match Cli::try_parse() {
        Ok(parsed) => parsed,
        Err(err) => match err.kind() {
            ErrorKind::DisplayHelp => {
                let root = Cli::command();
                let (target_cmd, invoked_path) = resolve_subcommand_from_args(&root, &raw_args);
                print!("{}", render_command_help(target_cmd, &invoked_path));
                return ExitCode::SUCCESS;
            }
            ErrorKind::DisplayVersion => {
                print!("{err}");
                return ExitCode::SUCCESS;
            }
            _ => {
                let help_cmd = contextual_help_command(&raw_args);
                let msg = clean_clap_error(&err);
                if is_zh() {
                    eprintln!("错误: {msg}");
                    eprintln!("提示: 运行 `{help_cmd}` 查看用法与示例。");
                } else {
                    eprintln!("error: {msg}");
                    eprintln!("hint: Run `{help_cmd}` for usage and examples.");
                }
                return ExitCode::from(2);
            }
        },
    };

    let base_paths = match StoragePaths::resolve(cli.dir.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let config = match Config::load(&base_paths.config_file()) {
        Ok(c) => c,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    set_language(resolve_language(cli.lang, config.language));

    let paths = match base_paths.with_data_dir_override(config.data_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let log_session = match init_logging(&paths.logs_dir, cli.verbose, cli.quiet, cli.no_color) {
        Ok(s) => s,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let registry = match InstanceRegistry::load(&paths.instances_file()) {
        Ok(r) => r,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let json_mode = cli.json;
    let mut ctx = AppContext {
        paths,
        config,
        registry,
        log_session,
        json: json_mode,
        quiet: cli.quiet,
        no_color: cli.no_color,
    };

    if let Err(err) = dispatch(cli, &mut ctx).await {
        error!(error = %err, "command failed");

        if should_auto_bundle(&err) {
            if let Ok(bundle) = create_error_bundle(
                &ctx.paths.logs_dir,
                None,
                &BundleInput {
                    error_message: Some(err.to_string()),
                    launcher_log: Some(ctx.log_session.session_log_path.clone()),
                    ..Default::default()
                },
            ) {
                if !json_mode {
                    if is_zh() {
                        eprintln!("已保存错误日志压缩包: {}", bundle.display());
                    } else {
                        eprintln!("Error log bundle saved to: {}", bundle.display());
                    }
                }
            }
        }

        report_error(&err, json_mode);
        return ExitCode::from(err.exit_code() as u8);
    }

    ExitCode::SUCCESS
}

/// Extracts the primary error reason from a clap parse error, stripping noisy usage/trailer lines
/// so we can display our own crisp `hint: Run '<cmd> --help'`.
fn clean_clap_error(err: &clap::Error) -> String {
    let rendered = err.render().to_string();
    let mut lines = Vec::new();
    for line in rendered.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Usage:") || trimmed.starts_with("For more information") {
            break;
        }
        if !trimmed.is_empty() {
            lines.push(line.strip_prefix("error: ").unwrap_or(line));
        }
    }
    if lines.is_empty() {
        err.to_string().trim().to_string()
    } else {
        lines.join("\n")
    }
}

fn should_auto_bundle(err: &WmlError) -> bool {
    matches!(
        err,
        WmlError::Network { .. }
            | WmlError::HttpStatus { .. }
            | WmlError::ChecksumMismatch { .. }
            | WmlError::Archive { .. }
            | WmlError::Loader { .. }
            | WmlError::Launch(_)
            | WmlError::IoPath { .. }
            | WmlError::Io(_)
    )
}

fn report_error(err: &WmlError, json_mode: bool) {
    if json_mode {
        let payload = serde_json::json!({
            "error": err.to_string(),
            "hint": err.hint(),
            "exit_code": err.exit_code(),
        });
        if let Ok(s) = serde_json::to_string_pretty(&payload) {
            eprintln!("{s}");
            return;
        }
    }

    if is_zh() {
        eprintln!("错误: {err}");
        if let Some(hint) = err.hint() {
            eprintln!("提示: {hint}");
        }
    } else {
        eprintln!("error: {err}");
        if let Some(hint) = err.hint() {
            eprintln!("hint: {hint}");
        }
    }
}
