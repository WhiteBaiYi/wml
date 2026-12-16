mod cli;
mod i18n;
mod render;
mod ui;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use tracing::error;

use crate::cli::args::{CfgCommands, Commands};
use crate::cli::{
    contextual_help_command, current_raw_args, dispatch, parse_dir_from_raw_args,
    parse_lang_from_raw_args, render_command_help, resolve_subcommand_from_args, run_init_wizard,
    should_auto_run_init_wizard, suggest_similar_command, AppContext, Cli,
};
use crate::i18n::{is_zh, resolve_language, set_language};
use crate::render::{emit_core_error, render_notice};
use wml_core::auth::AccountStore;
use wml_core::cfg::{
    migrate_legacy_config_if_needed, CommentLocale, Config, EnvOverrides, GlobalCliOverrides,
    LanguageSetting, LauncherState, ResolvedConfig, StoragePaths,
};
use wml_core::error::WmlError;
use wml_core::inst::InstanceRegistry;
use wml_core::log::bundle::{create_error_bundle, BundleInput};
use wml_core::log::init_logging;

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
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let raw_args = current_raw_args();
    let env_overrides = capture_env_overrides();

    // Initialize active CLI language early so `--help` and CLI parse error hints are localized.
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
    let no_color = cli.no_color || env_overrides.no_color;
    let global_cli = GlobalCliOverrides {
        lang: cli_lang,
        dir: cli.dir.clone(),
        quiet: cli.quiet,
        verbose: cli.verbose,
        no_color,
    };

    let base_paths = match StoragePaths::resolve(cli.dir.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            report_error(&e, cli.json, no_color);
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

    let had_config_toml = base_paths.config_file().exists();
    let had_legacy_json = base_paths.legacy_config_file().exists();

    let pre_comment_locale: CommentLocale = crate::i18n::current_language().into();
    let migration_report =
        match migrate_legacy_config_if_needed(&base_paths, &accounts, pre_comment_locale) {
            Ok(report) => report,
            Err(e) => {
                report_error(&e, cli.json, no_color);
                return ExitCode::from(e.exit_code() as u8);
            }
        };

    let config = match Config::load(&base_paths.config_file()) {
        Ok(c) => c,
        Err(e) => {
            report_error(&e, cli.json, no_color);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let resolved = ResolvedConfig::resolve(&global_cli, &env_overrides, &config);
    set_language(resolve_language(cli_lang, env_overrides.lang, config.language));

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
                eprintln!("! {}", render_notice(notice));
            }
        }
    }

    let paths = match base_paths.with_data_dir_override(config.data_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            report_error(&e, cli.json, no_color);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let log_session =
        match init_logging(&paths.logs_dir, cli.verbose, cli.quiet || cli.json, no_color) {
        Ok(s) => s,
        Err(e) => {
            report_error(&e, cli.json, no_color);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let state = match LauncherState::load(&paths.state_file()) {
        Ok(s) => s,
        Err(e) => {
            report_error(&e, cli.json, no_color);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let registry = match InstanceRegistry::load(&paths.instances_file()) {
        Ok(r) => r,
        Err(e) => {
            report_error(&e, cli.json, no_color);
            return ExitCode::from(e.exit_code() as u8);
        }
    };

    let json_mode = cli.json;
    let is_explicit_init = matches!(
        cli.command,
        Some(Commands::Cfg {
            action: CfgCommands::Init { .. }
        })
    );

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
        no_color,
        verbose: cli.verbose,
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
                report_error(&err, json_mode, no_color);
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

        report_error(&err, json_mode, no_color);
        return ExitCode::from(err.exit_code() as u8);
    }

    ExitCode::SUCCESS
}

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
        WmlError::ChecksumMismatch { .. } | WmlError::Launch(_) | WmlError::Network { .. }
    )
}

fn report_error(err: &WmlError, json_mode: bool, no_color: bool) {
    let suggestion = if let WmlError::InstanceNotFound { name } = err {
        suggest_similar_command(name).map(|cmd| {
            if is_zh() {
                format!(
                    "你是不是想输入模块 `wml {cmd}`？运行 `wml {cmd} -h` 或 `wml -h` 查看用法，或运行 `wml i ls` 查看已安装实例。"
                )
            } else {
                format!(
                    "Did you mean module `wml {cmd}`? Run `wml {cmd} -h` or `wml -h` for usage, or `wml i ls` to list installed instances."
                )
            }
        })
    } else {
        None
    };

    let core_err = err.to_core_error();
    emit_core_error(&core_err, suggestion.as_deref(), json_mode, no_color);
}
