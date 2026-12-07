mod cli;
mod ui;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use tracing::error;

use crate::cli::args::Commands;
use crate::cli::{
    contextual_help_command, current_raw_args, dispatch, parse_dir_from_raw_args,
    parse_lang_from_raw_args, render_command_help, resolve_subcommand_from_args, run_init_wizard,
    should_auto_run_init_wizard, suggest_similar_command, AppContext, Cli,
};
use wml_core::auth::AccountStore;
use wml_core::config::{
    migrate_legacy_config_if_needed, Config, EnvOverrides, GlobalCliOverrides, LauncherState,
    ResolvedConfig, StoragePaths,
};
use wml_core::error::WmlError;
use wml_core::i18n::{is_zh, resolve_language, set_language, LanguageSetting};
use wml_core::logging::bundle::{create_error_bundle, BundleInput};
use wml_core::logging::init_logging;
use wml_core::minecraft::InstanceRegistry;

fn capture_env_overrides() -> EnvOverrides {
    EnvOverrides {
        lang: env::var("WML_LANG")
            .ok()
            .and_then(|v| LanguageSetting::from_str(&v).ok()),
        dir: env::var_os("WML_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        msa_client_id: env::var("WML_MSA_CLIENT_ID")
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
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let raw_args = current_raw_args();
    let env_overrides = capture_env_overrides();

    // Initialize active language early so `--help` and CLI parse error hints are localized.
    let pre_lang = parse_lang_from_raw_args(&raw_args);
    let pre_dir = parse_dir_from_raw_args(&raw_args);
    let pre_cfg_lang = StoragePaths::resolve(pre_dir.as_deref())
        .ok()
        .and_then(|p| Config::load(&p.config_file()).ok())
        .map(|c| c.language)
        .unwrap_or(LanguageSetting::Auto);
    set_language(resolve_language(pre_lang, env_overrides.lang, pre_cfg_lang));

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

    let cli_lang: Option<LanguageSetting> = cli.lang.map(Into::into);
    let global_cli = GlobalCliOverrides {
        lang: cli_lang,
        dir: cli.dir.clone(),
        quiet: cli.quiet,
        verbose: cli.verbose,
        no_color: cli.no_color,
    };

    let base_paths = match StoragePaths::resolve(cli.dir.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            report_error(&e, cli.json);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let prefer_keyring = !matches!(
        env_overrides
            .keyring_backend
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("file" | "vault" | "disabled" | "off" | "0")
    );
    let accounts = AccountStore::new(base_paths.secrets_dir.clone(), prefer_keyring);

    // Check before migration whether this is a brand-new unconfigured install.
    let had_config_toml = base_paths.config_file().exists();
    let had_legacy_json = base_paths.legacy_config_file().exists();

    // Seamlessly migrate legacy v0.3 `config.json` -> `config.toml` + `state.json` + encrypted secrets
    // and scrub plaintext tokens from the legacy file once verified.
    let migration_report = match migrate_legacy_config_if_needed(
        &base_paths,
        &accounts,
        cli_lang,
        env_overrides.lang,
    ) {
        Ok(report) => report,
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

    let resolved = ResolvedConfig::resolve(&global_cli, &env_overrides, &config);
    set_language(resolved.language);

    if let Some(report) = &migration_report {
        if !cli.json && !cli.quiet {
            if is_zh() {
                eprintln!(
                    "已自动将旧版 config.json 迁移为 config.toml、state.json 与独立加密凭据存储（迁移 {} 个账号，已清除旧文件中的明文令牌）。",
                    report.migrated_accounts
                );
            } else {
                eprintln!(
                    "Migrated legacy config.json to config.toml, state.json, and isolated encrypted credential storage ({} account(s) migrated; plaintext tokens scrubbed).",
                    report.migrated_accounts
                );
            }
            if let Some(notice) = &report.fallback_notice {
                eprintln!("! {notice}");
            }
        }
    }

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

    let state = match LauncherState::load(&paths.state_file()) {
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
    let is_explicit_init = matches!(cli.command, Some(Commands::Init { .. }));

    let mut ctx = AppContext {
        paths,
        config,
        state,
        accounts,
        resolved,
        env: env_overrides,
        registry,
        log_session,
        json: json_mode,
        quiet: cli.quiet,
        no_color: cli.no_color,
    };

    // First-run interactive setup wizard when no config exists in an interactive terminal.
    if should_auto_run_init_wizard(
        had_config_toml,
        had_legacy_json,
        json_mode,
        cli.quiet,
        is_explicit_init,
    ) {
        if let Err(err) = run_init_wizard(&mut ctx, false).await {
            if !matches!(err, WmlError::Cancelled) {
                report_error(&err, json_mode);
                return ExitCode::from(err.exit_code() as u8);
            }
        }
    }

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

/// Only auto-package diagnostic `.zip` bundles for unexpected runtime/integrity failures.
/// Obvious user-input, validation, version-not-found, or network-unreachable errors should not
/// spam log bundles (users can always run `wml log export` manually, and game crashes auto-bundle).
fn should_auto_bundle(err: &WmlError) -> bool {
    matches!(err, WmlError::ChecksumMismatch { .. } | WmlError::Launch(_))
}

fn error_hint(err: &WmlError) -> Option<String> {
    if let WmlError::InstanceNotFound { name } = err {
        if let Some(cmd) = suggest_similar_command(name) {
            return Some(if is_zh() {
                format!("你是不是想输入命令 `wml {cmd}`？运行 `wml {cmd} --help` 或 `wml --help` 查看用法，或运行 `wml ls` 查看已安装实例。")
            } else {
                format!("Did you mean command `wml {cmd}`? Run `wml {cmd} --help` or `wml --help` for usage, or `wml ls` to list installed instances.")
            });
        }
    }
    err.hint()
}

fn report_error(err: &WmlError, json_mode: bool) {
    let hint = error_hint(err);
    if json_mode {
        let payload = serde_json::json!({
            "error": err.to_string(),
            "hint": hint,
            "exit_code": err.exit_code(),
        });
        if let Ok(s) = serde_json::to_string_pretty(&payload) {
            eprintln!("{s}");
            return;
        }
    }

    if is_zh() {
        eprintln!("错误: {err}");
        if let Some(hint) = hint {
            eprintln!("提示: {hint}");
        }
    } else {
        eprintln!("error: {err}");
        if let Some(hint) = hint {
            eprintln!("hint: {hint}");
        }
    }
}
