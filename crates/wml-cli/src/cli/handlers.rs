use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde_json::json;

use crate::cli::args::{
    AliasCommands, AuthCommands, Cli, Commands, ConfigCommands, InstanceCommands, JavaCommands,
    LaunchArgs, LogsCommands, ModpackCommands,
};
use crate::cli::init_wizard::{prompt_yes_no, run_init_wizard};
use crate::ui::TerminalEventSink;
use wml_core::auth::{
    login_microsoft_device_code, refresh_microsoft_account, resolve_client_id, AccountStore,
};
use wml_core::config::{
    Config, EnvOverrides, InstanceConfig, InstanceConfigPatch, JavaPreference, LaunchCliOverrides,
    LaunchConfig, LauncherState, ResolvedConfig, StoragePaths,
};
use wml_core::download::{Downloader, MirrorConfig};
use wml_core::error::{Result, WmlError};
use wml_core::events::{EventSinkExt, SpinnerGuard};
use wml_core::i18n::{is_zh, tr};
use wml_core::launch::{
    build_launch_plan, discover_all_javas, install_official_java_runtime,
    lookup_local_or_managed_java, remove_managed_runtime, resolve_component_for_spec,
    run_minecraft, BuildLaunchOptions, JavaRuntime, JavaSource, LocalJavaLookup, RunOptions,
};
use wml_core::loader::{install_instance, install_step_count, list_loader_versions, InstallRequest};
use wml_core::logging::bundle::{create_error_bundle, redact_sensitive_args, BundleInput};
use wml_core::logging::LogSession;
use wml_core::minecraft::{
    InstallState, InstanceRegistry, LoaderKind, VersionFilter, VersionManifest, VersionMetadata,
};
use wml_core::modpack::{inspect_modpack, install_modpack, ModpackInstallOptions};

pub struct AppContext {
    pub paths: StoragePaths,
    pub config: Config,
    pub state: LauncherState,
    pub accounts: AccountStore,
    pub resolved: ResolvedConfig,
    pub env: EnvOverrides,
    pub registry: InstanceRegistry,
    pub log_session: LogSession,
    pub json: bool,
    pub quiet: bool,
    pub no_color: bool,
}

impl AppContext {
    pub fn downloader(&self) -> Result<Downloader> {
        Downloader::new(self.resolved.max_concurrent_downloads)
    }

    pub fn mirror(&self) -> MirrorConfig {
        MirrorConfig::official()
    }

    pub fn sink(&self, total_steps: usize) -> TerminalEventSink {
        TerminalEventSink::new(total_steps, self.quiet || self.json, self.no_color)
    }

    pub fn client_id(&self) -> Result<String> {
        resolve_client_id(
            self.config.msa_client_id.as_deref(),
            self.env.msa_client_id.as_deref(),
        )
    }
}

/// Detects whether a unified `wml install <target>` argument refers to a local modpack/archive file.
pub fn is_local_archive_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return false;
    }
    if Path::new(trimmed).is_file() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with(".mrpack")
        || lower.ends_with(".zip")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar")
        || lower.ends_with(".7z")
        || trimmed.contains('/')
        || trimmed.contains('\\')
}

pub async fn dispatch(cli: Cli, ctx: &mut AppContext) -> Result<()> {
    match cli.command {
        None => {
            if !cli.quick_launch.has_explicit_launch_flags()
                && ctx.state.selected_instance.is_none()
            {
                if ctx.json {
                    println!(
                        "{}",
                        json!({
                            "selected_instance": null,
                            "hint": tr(
                                "No default instance is selected yet. Run `wml i 1.21.4 --select` or `wml --help`.",
                                "尚未设置默认实例。可运行 `wml i 1.21.4 --select` 安装并设为默认，或查看下方帮助。"
                            )
                        })
                    );
                } else {
                    if !ctx.quiet {
                        eprintln!(
                            "{}\n",
                            tr(
                                "No default instance selected yet. Install one with `wml i 1.21.4 --select`.",
                                "尚未设置默认实例，可运行 `wml i 1.21.4 --select` 安装并设为默认："
                            )
                        );
                    }
                    print!("{}", crate::cli::help::render_root_help());
                }
                return Ok(());
            }
            handle_launch(&cli.quick_launch, ctx).await
        }
        // Group 1: Play
        Some(Commands::Run(args)) => handle_launch(&args, ctx).await,
        Some(Commands::Install {
            target,
            search,
            filter,
            limit,
            name,
            aliases,
            loader,
            loader_version,
            into,
            java,
            no_isolate,
            select,
            force,
        }) => {
            if search {
                let loader_kind = loader.map(Into::into);
                match loader_kind {
                    None | Some(LoaderKind::Vanilla) => {
                        handle_remote_versions(
                            filter.into(),
                            None,
                            None,
                            target.as_deref(),
                            limit,
                            ctx,
                        )
                        .await
                    }
                    Some(mod_loader) => {
                        let mc_ver = target.as_deref().ok_or_else(|| {
                            WmlError::Config(if is_zh() {
                                format!(
                                    "查询 {mod_loader} 加载器版本时请指定游戏版本，例如：`wml i -s 26.2 -l {mod_loader} --limit 5`"
                                )
                            } else {
                                format!(
                                    "Specify a Minecraft version when searching {mod_loader} versions (e.g. `wml i -s 26.2 -l {mod_loader} --limit 5`)"
                                )
                            })
                        })?;
                        handle_remote_versions(
                            filter.into(),
                            Some(mod_loader),
                            Some(mc_ver),
                            None,
                            limit,
                            ctx,
                        )
                        .await
                    }
                }
            } else {
                let Some(target) = target else {
                    return Err(WmlError::Config(if is_zh() {
                        "请指定要安装的版本号或本地整合包路径，或使用 `-s` 搜索可用版本（运行 `wml i --help` 查看用法）。"
                            .into()
                    } else {
                        "Specify a version or local archive to install, or pass `-s` to search remote versions (run `wml i --help` for usage)."
                            .into()
                    }));
                };
                if is_local_archive_target(&target) {
                    handle_install_modpack_archive(
                        PathBuf::from(target),
                        name,
                        aliases,
                        into,
                        java,
                        select,
                        force,
                        ctx,
                    )
                    .await
                } else {
                    handle_install_version(
                        target,
                        name,
                        aliases,
                        loader.map(Into::into).unwrap_or(LoaderKind::Vanilla),
                        loader_version,
                        java,
                        no_isolate,
                        select,
                        force,
                        ctx,
                    )
                    .await
                }
            }
        }
        Some(Commands::Ls {
            remote,
            filter,
            search,
            limit,
        }) => {
            if remote {
                if !ctx.json && !ctx.quiet {
                    eprintln!(
                        "{}",
                        tr(
                            "Hint: `wml ls --remote` has moved to `wml i -s`; please use `wml i -s` instead.",
                            "提示: `wml ls --remote` 已合并至 `wml i -s`，建议后续改用 `wml i -s`。"
                        )
                    );
                }
                handle_remote_versions(filter.into(), None, None, search.as_deref(), limit, ctx)
                    .await
            } else {
                handle_list_local(ctx)
            }
        }
        Some(Commands::Use { instance }) => handle_use_instance(&instance, ctx),

        // Group 2: Manage
        Some(Commands::Instance { action }) => handle_instance(action, ctx),
        Some(Commands::Java { action }) => handle_java(action, ctx).await,
        Some(Commands::Auth { action }) => handle_auth(action, ctx).await,
        Some(Commands::Config { action }) => handle_config(action, ctx),
        Some(Commands::Modpack { action }) => handle_modpack(action, ctx).await,

        // Group 3: Tools
        Some(Commands::Init { force }) => run_init_wizard(ctx, force).await,
        Some(Commands::Versions {
            filter,
            loader,
            mc_version,
            search,
            limit,
        }) => {
            handle_remote_versions(
                filter.into(),
                loader.map(Into::into),
                mc_version.as_deref(),
                search.as_deref(),
                limit,
                ctx,
            )
            .await
        }
        Some(Commands::Logs { action }) => handle_logs(action, ctx),

        // Hidden legacy top-level shortcuts
        Some(Commands::Info { instance }) => handle_info(instance.as_deref(), ctx),
        Some(Commands::Remove { instance, yes }) => handle_remove(&instance, yes, ctx),
        Some(Commands::Alias { action }) => handle_alias(action, ctx),
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_install_version(
    version: String,
    name: Option<String>,
    aliases: Vec<String>,
    loader: LoaderKind,
    loader_version: Option<String>,
    java: Option<String>,
    no_isolate: bool,
    select: bool,
    force: bool,
    ctx: &mut AppContext,
) -> Result<()> {
    let downloader = ctx.downloader()?;
    let mirror = ctx.mirror();
    let sink = ctx.sink(install_step_count(loader));
    let display_name = name
        .as_deref()
        .map(str::to_string)
        .unwrap_or_else(|| match loader {
            LoaderKind::Vanilla => version.clone(),
            other => format!("{other}-{version}"),
        });
    sink.header(if is_zh() {
        format!(
            "开始安装 '{display_name}' (Minecraft {version}, 加载器: {loader}, 下载源: {})",
            mirror.source
        )
    } else {
        format!(
            "Installing '{display_name}' (Minecraft {version}, loader: {loader}, source: {})",
            mirror.source
        )
    });

    let instance = install_instance(
        &InstallRequest {
            mc_version: &version,
            instance_name: name.as_deref(),
            aliases: &aliases,
            loader,
            loader_version: loader_version.as_deref(),
            isolated: !no_isolate,
            java_override: java.as_deref(),
            select_after: select,
            force,
        },
        &ctx.paths,
        &ctx.config,
        &mut ctx.state,
        &mut ctx.registry,
        &downloader,
        &mirror,
        &sink,
    )
    .await?;

    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&instance)
                .map_err(|e| WmlError::json("serializing installed instance", e))?
        );
    } else {
        sink.finish(if is_zh() {
            format!(
                "已安装 '{}' [ID: {}] (Minecraft {}, {})",
                instance.name,
                instance.id,
                instance.minecraft_version,
                format_loader(instance.loader, instance.loader_version.as_deref())
            )
        } else {
            format!(
                "installed '{}' [ID: {}] (Minecraft {}, {})",
                instance.name,
                instance.id,
                instance.minecraft_version,
                format_loader(instance.loader, instance.loader_version.as_deref())
            )
        });
        if ctx.state.selected_instance.as_deref() == Some(instance.name.as_str()) {
            if is_zh() {
                println!(
                    "默认实例: '{}' (ID: {}) — 直接运行 `wml` 或 `wml {}` 即可启动。",
                    instance.name, instance.id, instance.id
                );
            } else {
                println!(
                    "Default instance: '{}' (ID: {}) — run `wml` or `wml {}` to launch.",
                    instance.name, instance.id, instance.id
                );
            }
        } else if is_zh() {
            println!(
                "安装就绪: 运行 `wml {}` 或 `wml {}` 启动。",
                instance.id, instance.name
            );
        } else {
            println!(
                "Ready: run `wml {}` or `wml {}` to launch.",
                instance.id, instance.name
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_install_modpack_archive(
    archive: PathBuf,
    name: Option<String>,
    aliases: Vec<String>,
    into: Option<String>,
    java: Option<String>,
    select: bool,
    force: bool,
    ctx: &mut AppContext,
) -> Result<()> {
    let downloader = ctx.downloader()?;
    let mirror = ctx.mirror();
    let sink = ctx.sink(9);
    sink.header(format!(
        "Installing archive '{}' (source: {})",
        archive.display(),
        mirror.source
    ));
    let (instance, warnings) = install_modpack(
        &ModpackInstallOptions {
            archive_path: &archive,
            instance_name: name.as_deref(),
            aliases: &aliases,
            into_instance: into.as_deref(),
            select_after: select,
            force,
            java_override: java.as_deref(),
        },
        &ctx.paths,
        &ctx.config,
        &mut ctx.state,
        &mut ctx.registry,
        &downloader,
        &mirror,
        &sink,
    )
    .await?;

    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "instance": instance,
                "warnings": warnings,
            }))
            .map_err(|e| WmlError::json("serializing modpack install result", e))?
        );
    } else {
        sink.finish(format!(
            "installed '{}' [ID: {}] (Minecraft {}, {})",
            instance.name,
            instance.id,
            instance.minecraft_version,
            format_loader(instance.loader, instance.loader_version.as_deref())
        ));
        println!(
            "Ready: run `wml {}` or `wml {}` to launch.",
            instance.id, instance.name
        );
        for w in warnings {
            eprintln!("Warning: {w}");
        }
    }
    Ok(())
}

fn handle_use_instance(instance: &str, ctx: &mut AppContext) -> Result<()> {
    let resolved = ctx.registry.resolve(instance)?.clone();
    ctx.state.selected_instance = Some(resolved.name.clone());
    ctx.state.save(&ctx.paths.state_file())?;
    if ctx.json {
        println!(
            "{}",
            json!({
                "selected_instance": resolved.name,
                "id": resolved.id,
                "aliases": resolved.aliases,
            })
        );
    } else if is_zh() {
        println!("已将默认实例设为: {} (ID: {})", resolved.name, resolved.id);
    } else {
        println!(
            "Selected default instance: {} (ID: {})",
            resolved.name, resolved.id
        );
    }
    Ok(())
}

async fn resolve_java_with_interactive_prompt(
    launch_cfg: &LaunchConfig,
    version_meta: &VersionMetadata,
    dry_run: bool,
    ctx: &AppContext,
) -> Result<JavaRuntime> {
    let required_major = version_meta.required_java_major();
    let required_component = version_meta
        .java_version
        .as_ref()
        .map(|j| j.component.as_str())
        .filter(|s| !s.trim().is_empty());

    // Step 1: Always scan WML-managed runtimes and local system Java FIRST (zero downloads!).
    let lookup = lookup_local_or_managed_java(
        &launch_cfg.java_preference,
        required_major,
        required_component,
        &ctx.paths,
    )?;

    match lookup {
        LocalJavaLookup::Exact(rt) => Ok(rt),
        LocalJavaLookup::CompatibleFallback {
            runtime,
            target_major,
            suggested_component,
        } => {
            if dry_run {
                return Ok(runtime);
            }
            if launch_cfg.java_auto_download {
                let downloader = ctx.downloader()?;
                let java_sink = ctx.sink(3);
                if let Ok((_, rt)) = install_official_java_runtime(
                    &suggested_component,
                    &ctx.paths,
                    &downloader,
                    &java_sink,
                )
                .await
                {
                    return Ok(rt);
                }
                return Ok(runtime);
            }
            // Interactive TTY: inform user and ASK before downloading anything!
            if !ctx.json && !ctx.quiet && io::stdin().is_terminal() && io::stderr().is_terminal() {
                let prompt = if is_zh() {
                    format!(
                        "本机未找到精确匹配的 Java {target_major}（检测到本机 Java {}），是否从 Mojang 官方源下载 Java {target_major} ({suggested_component})？[y/N]: ",
                        runtime.raw_version
                    )
                } else {
                    format!(
                        "Exact Java {target_major} not found locally (found local Java {}). Download official Mojang Java {target_major} ({suggested_component})? [y/N]: ",
                        runtime.raw_version
                    )
                };
                if prompt_yes_no(&prompt, false)? {
                    let downloader = ctx.downloader()?;
                    let java_sink = ctx.sink(3);
                    let (_, rt) = install_official_java_runtime(
                        &suggested_component,
                        &ctx.paths,
                        &downloader,
                        &java_sink,
                    )
                    .await?;
                    return Ok(rt);
                }
            }
            Ok(runtime)
        }
        LocalJavaLookup::Missing {
            target_major,
            suggested_component,
        } => {
            if dry_run {
                return Err(WmlError::JavaNotFound);
            }
            if launch_cfg.java_auto_download {
                let downloader = ctx.downloader()?;
                let java_sink = ctx.sink(3);
                let (_, rt) = install_official_java_runtime(
                    &suggested_component,
                    &ctx.paths,
                    &downloader,
                    &java_sink,
                )
                .await?;
                return Ok(rt);
            }
            if !ctx.json && !ctx.quiet && io::stdin().is_terminal() && io::stderr().is_terminal() {
                let prompt = if is_zh() {
                    format!(
                        "未在你的电脑或 WML 托管目录中找到 Java {target_major}。是否现在从 Mojang 官方源下载 Java {target_major} ({suggested_component})？[y/N]: "
                    )
                } else {
                    format!(
                        "Java {target_major} was not found locally or in WML managed runtimes. Download official Mojang Java {target_major} ({suggested_component}) now? [y/N]: "
                    )
                };
                if prompt_yes_no(&prompt, false)? {
                    let downloader = ctx.downloader()?;
                    let java_sink = ctx.sink(3);
                    let (_, rt) = install_official_java_runtime(
                        &suggested_component,
                        &ctx.paths,
                        &downloader,
                        &java_sink,
                    )
                    .await?;
                    return Ok(rt);
                }
            }
            Err(WmlError::JavaNotFound)
        }
    }
}

async fn handle_launch(args: &LaunchArgs, ctx: &mut AppContext) -> Result<()> {
    let target_query = match &args.instance {
        Some(q) => q.clone(),
        None => ctx
            .state
            .selected_instance
            .clone()
            .ok_or(WmlError::NoSelectedInstance)?,
    };

    let instance = ctx.registry.resolve(&target_query)?.clone();
    if instance.state != InstallState::Ready {
        return Err(WmlError::Config(if is_zh() {
            format!(
                "实例 '{}' (ID: {}) 尚未安装完成（当前状态：{}），无法启动。请重新运行安装命令继续修复，或运行 `wml inst rm {}` 清理残留文件。",
                instance.name, instance.id, instance.state, instance.id
            )
        } else {
            format!(
                "instance '{}' (ID: {}) is incomplete (state: {}) and cannot be launched. Re-run install to resume, or run `wml inst rm {}` to clean it up.",
                instance.name, instance.id, instance.state, instance.id
            )
        }));
    }

    // Mandatory authentication and game ownership verification gate before launch.
    let mut account = ctx
        .accounts
        .active_account(ctx.state.selected_account.as_deref())?;
    if !account.is_token_valid() {
        let client_id = ctx.client_id()?;
        let sink = ctx.sink(1);
        let spin = SpinnerGuard::start(
            &sink,
            tr(
                "Refreshing account session & verifying game ownership...",
                "正在刷新登录令牌并校验正版游戏所有权...",
            ),
        );
        let refreshed_res = refresh_microsoft_account(&client_id, &account.refresh_token).await;
        spin.finish();
        let refreshed = refreshed_res?;
        let outcome = ctx.accounts.save_account(&refreshed)?;
        if let Some(notice) = outcome.first_fallback_notice {
            if !ctx.json && !ctx.quiet {
                eprintln!("! {notice}");
            }
        }
        ctx.state.selected_account = Some(refreshed.username.clone());
        ctx.state.save(&ctx.paths.state_file())?;
        account = refreshed;
    }

    let version_json_path = instance.version_json_path(&ctx.paths);
    let version_meta = VersionMetadata::load_file(&version_json_path)?;

    let inst_cfg = InstanceConfig::load_if_exists(&instance.instance_config_path(&ctx.paths))?;
    let inst_overrides = inst_cfg.as_ref().map(InstanceConfig::to_overrides);

    let show_game_log_override = if args.with_log {
        Some(true)
    } else if args.no_log {
        Some(false)
    } else {
        None
    };
    let launch_cfg = LaunchConfig::resolve(
        &LaunchCliOverrides {
            java: args.java.clone(),
            max_memory_mb: args.memory,
            isolate: if args.no_isolate { Some(false) } else { None },
            show_game_log: show_game_log_override,
        },
        &ctx.env,
        &instance,
        inst_overrides.as_ref(),
        &ctx.config,
    );

    let java =
        resolve_java_with_interactive_prompt(&launch_cfg, &version_meta, args.dry_run, ctx).await?;

    let plan = build_launch_plan(&BuildLaunchOptions {
        instance: &instance,
        version: &version_meta,
        paths: &ctx.paths,
        launch_config: &launch_cfg,
        account: &account,
    })?;

    if args.dry_run {
        let redacted = redact_sensitive_args(&plan.full_args());
        if ctx.json {
            println!(
                "{}",
                json!({
                    "instance": instance.name,
                    "account": account.username,
                    "ownership_verified": account.ownership_verified,
                    "java": java.path,
                    "java_version": java.raw_version,
                    "working_dir": plan.working_dir,
                    "args": redacted,
                })
            );
        } else {
            println!("Java: {} ({})", java.path.display(), java.raw_version);
            println!("Account: {} (verified)", account.username);
            println!("Working Dir: {}", plan.working_dir.display());
            println!("Command: {} {}", java.path.display(), redacted.join(" "));
        }
        return Ok(());
    }

    let with_log = launch_cfg.show_game_log;

    if let Ok(entry) = ctx.registry.get_mut(&instance.name) {
        entry.last_played = Some(Utc::now());
        let _ = ctx.registry.save(&ctx.paths.instances_file());
    }

    let sink = ctx.sink(1);
    let outcome = run_minecraft(&RunOptions {
        instance: &instance,
        java: &java,
        plan: &plan,
        paths: &ctx.paths,
        log_session: &ctx.log_session,
        with_log,
        sink: &sink,
    })
    .await?;

    if ctx.json {
        println!(
            "{}",
            json!({
                "instance": instance.name,
                "exit_code": outcome.exit_code,
                "stdout_log": outcome.stdout_log,
                "stderr_log": outcome.stderr_log,
            })
        );
    }

    Ok(())
}

fn handle_list_local(ctx: &AppContext) -> Result<()> {
    let selected = ctx.state.selected_instance.as_deref();
    let ordered = ctx.registry.list_by_id();
    if ctx.json {
        let items: Vec<_> = ordered
            .iter()
            .map(|inst| {
                json!({
                    "id": inst.id,
                    "name": inst.name,
                    "aliases": inst.aliases,
                    "state": inst.state,
                    "selected": selected == Some(inst.name.as_str()),
                    "minecraft_version": inst.minecraft_version,
                    "loader": inst.loader,
                    "loader_version": inst.loader_version,
                    "isolated": inst.isolated,
                    "path": inst.instance_dir(&ctx.paths),
                    "last_played": inst.last_played,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&items)
                .map_err(|e| WmlError::json("serializing instance list", e))?
        );
        return Ok(());
    }

    if ordered.is_empty() {
        println!(
            "{}",
            tr("No instances installed yet.", "尚未安装任何实例。")
        );
        eprintln!(
            "{}",
            tr(
                "Hint: Run `wml i latest --select` to install the latest release.",
                "提示: 运行 `wml i latest --select` 安装最新正式版。"
            )
        );
        return Ok(());
    }

    println!(
        "{:<2} {:<4} {:<20} {:<14} {:<10} {:<10} {:<20} DIRECTORY",
        "", "ID", "NAME", "ALIASES", "STATUS", "MINECRAFT", "LOADER"
    );
    for inst in ordered {
        let marker = if selected == Some(inst.name.as_str()) {
            "*"
        } else {
            ""
        };
        let alias_str = if inst.aliases.is_empty() {
            "-".to_string()
        } else {
            inst.aliases.join(",")
        };
        let state_str = format_install_state(inst.state);
        let loader_str = format_loader(inst.loader, inst.loader_version.as_deref());
        println!(
            "{:<2} {:<4} {:<20} {:<14} {:<10} {:<10} {:<20} {}",
            marker,
            inst.id,
            inst.name,
            alias_str,
            state_str,
            inst.minecraft_version,
            loader_str,
            inst.instance_dir(&ctx.paths).display()
        );
    }
    Ok(())
}

fn format_install_state(state: InstallState) -> &'static str {
    if is_zh() {
        match state {
            InstallState::Ready => "就绪",
            InstallState::Installing => "未完成",
            InstallState::Failed => "失败",
        }
    } else {
        match state {
            InstallState::Ready => "ready",
            InstallState::Installing => "installing",
            InstallState::Failed => "failed",
        }
    }
}

async fn handle_remote_versions(
    filter: VersionFilter,
    loader: Option<LoaderKind>,
    mc_version: Option<&str>,
    search: Option<&str>,
    limit: usize,
    ctx: &AppContext,
) -> Result<()> {
    let downloader = ctx.downloader()?;
    let mirror = ctx.mirror();
    let sink = ctx.sink(1);

    if let Some(loader_kind) = loader {
        let mc_ver = mc_version.ok_or_else(|| {
            WmlError::Config(format!(
                "Specify a Minecraft version when listing {loader_kind} versions (e.g. `wml i -s 26.2 -l {loader_kind} --limit 5`)"
            ))
        })?;
        let spin = SpinnerGuard::start(
            &sink,
            format!("Fetching {loader_kind} versions for Minecraft {mc_ver}..."),
        );
        let res = list_loader_versions(loader_kind, mc_ver, &downloader, &mirror).await;
        spin.finish();
        let mut versions = res?;
        if let Some(q) = search {
            let ql = q.to_ascii_lowercase();
            versions.retain(|v| v.version.to_ascii_lowercase().contains(&ql));
        }
        if limit > 0 {
            versions.truncate(limit);
        }

        if ctx.json {
            let items: Vec<_> = versions
                .iter()
                .map(|v| json!({ "version": v.version, "stable": v.stable }))
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&items)
                    .map_err(|e| WmlError::json("serializing loader versions", e))?
            );
        } else if versions.is_empty() {
            println!("No {loader_kind} versions found for Minecraft {mc_ver}.");
        } else {
            println!("{:<28} STABILITY", "VERSION");
            for v in versions {
                println!(
                    "{:<28} {}",
                    v.version,
                    if v.stable { "stable" } else { "beta/dev" }
                );
            }
        }
        return Ok(());
    }

    let spin = SpinnerGuard::start(
        &sink,
        format!("Fetching Minecraft version manifest ({})...", mirror.source),
    );
    let manifest_res = VersionManifest::fetch(&downloader, &mirror).await;
    spin.finish();
    let manifest = manifest_res?;
    let max = if limit == 0 { None } else { Some(limit) };
    let filtered = manifest.filter(filter, search, max);

    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "latest": manifest.latest,
                "versions": filtered,
            }))
            .map_err(|e| WmlError::json("serializing remote versions", e))?
        );
    } else {
        println!(
            "Latest release: {} | Latest snapshot: {}",
            manifest.latest.release, manifest.latest.snapshot
        );
        println!("{:<18} {:<12} RELEASED", "VERSION", "TYPE");
        for v in filtered {
            let date = v.release_time.get(..10).unwrap_or(&v.release_time);
            println!("{:<18} {:<12} {}", v.id, v.version_type, date);
        }
    }
    Ok(())
}

async fn handle_modpack(action: ModpackCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        ModpackCommands::Inspect { archive } => {
            let info = inspect_modpack(&archive, &ctx.paths)?;
            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&info)
                        .map_err(|e| WmlError::json("serializing modpack inspection", e))?
                );
            } else {
                println!("Archive Format : {}", info.archive_format);
                println!("Modpack Type   : {}", info.modpack_type);
                println!("Name           : {}", info.name);
                if let Some(v) = info.version {
                    println!("Pack Version   : {v}");
                }
                if let Some(mc) = info.minecraft_version {
                    println!("Minecraft      : {mc}");
                }
                if let Some(l) = info.loader {
                    println!(
                        "Loader         : {}",
                        format_loader(l, info.loader_version.as_deref())
                    );
                }
                println!("Indexed Files  : {}", info.file_count);
            }
            Ok(())
        }
        ModpackCommands::Install {
            archive,
            name,
            aliases,
            into,
            java,
            select,
            force,
        } => {
            handle_install_modpack_archive(archive, name, aliases, into, java, select, force, ctx)
                .await
        }
    }
}

fn handle_alias(action: AliasCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        AliasCommands::Add { instance, alias } => {
            let owner = ctx.registry.add_alias(&instance, &alias)?;
            ctx.registry.save(&ctx.paths.instances_file())?;
            let inst = ctx.registry.get(&owner)?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "id": inst.id,
                        "instance": inst.name,
                        "alias": alias,
                        "aliases": inst.aliases,
                    })
                );
            } else {
                println!(
                    "Added alias '{alias}' -> '{}' (ID: {}). Launch with `wml {alias}`.",
                    inst.name, inst.id
                );
            }
            Ok(())
        }
        AliasCommands::Rm { alias } => {
            let owner = ctx.registry.remove_alias(&alias)?;
            ctx.registry.save(&ctx.paths.instances_file())?;
            if ctx.json {
                println!("{}", json!({ "removed_alias": alias, "instance": owner }));
            } else {
                println!("Removed alias '{alias}' from '{owner}'.");
            }
            Ok(())
        }
        AliasCommands::Ls { instance } => {
            let targets: Vec<_> = match instance {
                Some(q) => vec![ctx.registry.resolve(&q)?],
                None => ctx.registry.list_by_id(),
            };
            if ctx.json {
                let items: Vec<_> = targets
                    .iter()
                    .map(|i| {
                        json!({
                            "id": i.id,
                            "instance": i.name,
                            "aliases": i.aliases,
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items)
                        .map_err(|e| WmlError::json("serializing aliases", e))?
                );
            } else if targets.is_empty() {
                println!("No instances installed.");
            } else {
                println!("{:<4} {:<22} ALIASES", "ID", "INSTANCE");
                for inst in targets {
                    let alias_str = if inst.aliases.is_empty() {
                        "-".to_string()
                    } else {
                        inst.aliases.join(", ")
                    };
                    println!("{:<4} {:<22} {}", inst.id, inst.name, alias_str);
                }
            }
            Ok(())
        }
    }
}

fn handle_info(name: Option<&str>, ctx: &AppContext) -> Result<()> {
    let target = match name {
        Some(n) => n.to_string(),
        None => ctx
            .state
            .selected_instance
            .clone()
            .ok_or(WmlError::NoSelectedInstance)?,
    };
    let inst = ctx.registry.resolve(&target)?;
    let dir = inst.instance_dir(&ctx.paths);
    let inst_cfg_path = inst.instance_config_path(&ctx.paths);
    let inst_cfg = InstanceConfig::load_if_exists(&inst_cfg_path)?;
    let effective_cfg = inst_cfg.clone().unwrap_or_else(|| {
        InstanceConfig::from_global_template(&ctx.config, inst.java.as_deref(), inst.isolated)
    });
    let effective_java = effective_cfg.java.selection.clone();
    let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);

    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "instance": inst,
                "selected": ctx.state.selected_instance.as_deref() == Some(inst.name.as_str()),
                "instance_dir": dir,
                "instance_config": inst_cfg_path,
                "config": effective_cfg,
                "java_selection": effective_java,
                "game_dir": game_dir,
            }))
            .map_err(|e| WmlError::json("serializing instance info", e))?
        );
    } else {
        println!("ID          : {}", inst.id);
        println!("Name        : {}", inst.name);
        println!("State       : {}", format_install_state(inst.state));
        println!(
            "Aliases     : {}",
            if inst.aliases.is_empty() {
                "(none)".to_string()
            } else {
                inst.aliases.join(", ")
            }
        );
        println!("Minecraft   : {}", inst.minecraft_version);
        println!(
            "Loader      : {}",
            format_loader(inst.loader, inst.loader_version.as_deref())
        );
        println!("Version ID  : {}", inst.version_id);
        println!("Isolated    : {}", effective_cfg.isolated.unwrap_or(inst.isolated));
        println!("Java        : {}", effective_java);
        println!(
            "Max Memory  : {}",
            effective_cfg
                .max_memory_mb
                .map(|m| format!("{m} MiB"))
                .unwrap_or_else(|| format!("inherit ({} MiB)", ctx.config.max_memory_mb))
        );
        println!("Config File : {}", inst_cfg_path.display());
        println!("Instance Dir: {}", dir.display());
        println!("Game Dir    : {}", game_dir.display());
        println!("Created At  : {}", inst.created_at.to_rfc3339());
        if let Some(lp) = inst.last_played {
            println!("Last Played : {}", lp.to_rfc3339());
        }
    }
    Ok(())
}

fn handle_remove(query: &str, yes: bool, ctx: &mut AppContext) -> Result<()> {
    let inst = ctx.registry.resolve(query)?.clone();
    let dir = inst.instance_dir(&ctx.paths);

    if !yes {
        confirm_destructive(&format!(
            "Remove instance '{}' (ID: {}) and delete '{}'?",
            inst.name,
            inst.id,
            dir.display()
        ))?;
    }

    ctx.registry.remove(&inst.name)?;
    ctx.registry.save(&ctx.paths.instances_file())?;
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| WmlError::io_path(&dir, e))?;
    }
    if ctx.state.selected_instance.as_deref() == Some(inst.name.as_str()) {
        ctx.state.selected_instance = ctx
            .registry
            .list_by_id()
            .first()
            .map(|i| i.name.clone());
        ctx.state.save(&ctx.paths.state_file())?;
    }

    if ctx.json {
        println!("{}", json!({ "removed": inst.name, "id": inst.id }));
    } else {
        println!("Removed instance '{}' (ID: {}).", inst.name, inst.id);
    }
    Ok(())
}

async fn handle_auth(action: AuthCommands, ctx: &mut AppContext) -> Result<()> {
    let zh = is_zh();
    match action {
        AuthCommands::Login => {
            let client_id = ctx.client_id()?;
            let sink = ctx.sink(1);
            let account = login_microsoft_device_code(&client_id, &sink).await?;
            let outcome = ctx.accounts.save_account(&account)?;
            if let Some(notice) = outcome.first_fallback_notice {
                if !ctx.json && !ctx.quiet {
                    eprintln!("! {notice}");
                }
            }
            ctx.state.selected_account = Some(account.username.clone());
            ctx.state.save(&ctx.paths.state_file())?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "username": account.username,
                        "uuid": account.uuid,
                        "ownership_verified": account.ownership_verified,
                        "expires_at": account.expires_at,
                        "credential_storage": outcome.backend,
                    })
                );
            } else if zh {
                println!(
                    "登录并校验正版所有权成功: {} (UUID: {}, 凭据存储: {})",
                    account.username, account.uuid, outcome.backend
                );
            } else {
                println!(
                    "Signed in and verified game ownership: {} (UUID: {}, storage: {})",
                    account.username, account.uuid, outcome.backend
                );
            }
            Ok(())
        }
        AuthCommands::Refresh => {
            let active = ctx
                .accounts
                .active_account(ctx.state.selected_account.as_deref())?;
            let client_id = ctx.client_id()?;
            let refreshed = refresh_microsoft_account(&client_id, &active.refresh_token).await?;
            let outcome = ctx.accounts.save_account(&refreshed)?;
            if let Some(notice) = outcome.first_fallback_notice {
                if !ctx.json && !ctx.quiet {
                    eprintln!("! {notice}");
                }
            }
            ctx.state.selected_account = Some(refreshed.username.clone());
            ctx.state.save(&ctx.paths.state_file())?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "username": refreshed.username,
                        "uuid": refreshed.uuid,
                        "ownership_verified": refreshed.ownership_verified,
                        "expires_at": refreshed.expires_at,
                    })
                );
            } else if zh {
                println!(
                    "已刷新令牌并重新校验游戏所有权: {} (有效期至 {})",
                    refreshed.username,
                    refreshed.expires_at.to_rfc3339()
                );
            } else {
                println!(
                    "Refreshed session and re-verified ownership: {} (expires {})",
                    refreshed.username,
                    refreshed.expires_at.to_rfc3339()
                );
            }
            Ok(())
        }
        AuthCommands::Status => match ctx
            .accounts
            .active_account(ctx.state.selected_account.as_deref())
        {
            Ok(acc) => {
                let valid = acc.is_token_valid();
                if ctx.json {
                    println!(
                        "{}",
                        json!({
                            "authenticated": true,
                            "username": acc.username,
                            "uuid": acc.uuid,
                            "ownership_verified": acc.ownership_verified,
                            "token_valid": valid,
                            "expires_at": acc.expires_at,
                        })
                    );
                } else if zh {
                    println!("当前账号   : {}", acc.username);
                    println!("UUID       : {}", acc.uuid);
                    println!(
                        "正版所有权 : {}",
                        if acc.ownership_verified { "已校验" } else { "未校验" }
                    );
                    println!(
                        "令牌状态   : {}",
                        if valid { "有效" } else { "已过期（启动时将自动刷新）" }
                    );
                } else {
                    println!("Account    : {}", acc.username);
                    println!("UUID       : {}", acc.uuid);
                    println!(
                        "Ownership  : {}",
                        if acc.ownership_verified { "verified" } else { "unverified" }
                    );
                    println!(
                        "Session    : {}",
                        if valid { "valid" } else { "expired (will refresh on launch)" }
                    );
                }
                Ok(())
            }
            Err(_) => {
                if ctx.json {
                    println!(
                        "{}",
                        json!({
                            "authenticated": false,
                            "ownership_verified": false,
                        })
                    );
                } else if zh {
                    println!("尚未登录任何已认证账号。");
                    eprintln!("提示: 运行 `wml auth login` 完成官方正版登录与所有权校验。");
                } else {
                    println!("Not signed in.");
                    eprintln!("Hint: Run `wml auth login` to sign in and verify game ownership.");
                }
                Ok(())
            }
        },
        AuthCommands::Ls => {
            let summaries = ctx.accounts.list_summaries()?;
            let active = ctx.state.selected_account.as_deref();
            if ctx.json {
                let items: Vec<_> = summaries
                    .iter()
                    .map(|a| {
                        json!({
                            "username": a.username,
                            "uuid": a.uuid,
                            "ownership_verified": a.ownership_verified,
                            "token_valid": a.is_not_expired(),
                            "expires_at": a.expires_at,
                            "storage": a.storage,
                            "selected": active == Some(a.username.as_str()),
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items)
                        .map_err(|e| WmlError::json("serializing accounts", e))?
                );
            } else if summaries.is_empty() {
                println!(
                    "{}",
                    tr(
                        "No authenticated accounts saved.",
                        "尚未保存任何已认证账号。"
                    )
                );
                eprintln!(
                    "{}",
                    tr(
                        "Hint: Run `wml auth login` to sign in and verify game ownership.",
                        "提示: 运行 `wml auth login` 完成正版登录与所有权校验。"
                    )
                );
            } else {
                println!(
                    "{:<2} {:<18} {:<10} {:<15} UUID",
                    "", "USERNAME", "STATUS", "STORAGE"
                );
                for a in &summaries {
                    let mark = if active == Some(a.username.as_str()) {
                        "*"
                    } else {
                        ""
                    };
                    let status = if a.is_not_expired() {
                        tr("verified", "已认证")
                    } else {
                        tr("expired", "需刷新")
                    };
                    println!(
                        "{:<2} {:<18} {:<10} {:<15} {}",
                        mark, a.username, status, a.storage, a.uuid
                    );
                }
            }
            Ok(())
        }
        AuthCommands::Use { username } => {
            let summaries = ctx.accounts.list_summaries()?;
            if !summaries.iter().any(|a| a.username == username) {
                return Err(WmlError::Account(format!(
                    "Authenticated account '{username}' not found; sign in first with `wml auth login`"
                )));
            }
            ctx.state.selected_account = Some(username.clone());
            ctx.state.save(&ctx.paths.state_file())?;
            if ctx.json {
                println!("{}", json!({ "selected_account": username }));
            } else if zh {
                println!("已切换当前账号: {username}");
            } else {
                println!("Selected account: {username}");
            }
            Ok(())
        }
        AuthCommands::Logout { username } => {
            let target_user = match username {
                Some(u) => u,
                None => ctx
                    .state
                    .selected_account
                    .clone()
                    .or_else(|| {
                        ctx.accounts
                            .list_summaries()
                            .ok()
                            .and_then(|v| v.first().map(|a| a.username.clone()))
                    })
                    .ok_or(WmlError::AuthenticationRequired)?,
            };
            let removed = ctx.accounts.remove_account(&target_user)?;
            if removed.is_none() {
                return Err(WmlError::Account(format!(
                    "Account '{target_user}' not found"
                )));
            }
            if ctx.state.selected_account.as_deref() == Some(target_user.as_str()) {
                let remaining = ctx.accounts.list_summaries()?;
                ctx.state.selected_account = remaining.first().map(|a| a.username.clone());
                ctx.state.save(&ctx.paths.state_file())?;
            }
            if ctx.json {
                println!("{}", json!({ "removed": target_user }));
            } else if zh {
                println!("已退出并移除账号 '{target_user}'。");
            } else {
                println!("Signed out and removed account '{target_user}'.");
            }
            Ok(())
        }
    }
}

fn handle_config(action: ConfigCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        ConfigCommands::Ls => {
            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&ctx.config)
                        .map_err(|e| WmlError::json("serializing config", e))?
                );
            } else {
                for key in Config::valid_keys() {
                    let val = ctx.config.get_key(key)?;
                    println!(
                        "{:<26} = {}",
                        key,
                        if val.is_empty() { "(unset)" } else { &val }
                    );
                }
            }
            Ok(())
        }
        ConfigCommands::Get { key } => {
            let val = match key.as_str() {
                "selected_instance" => ctx.state.selected_instance.clone().unwrap_or_default(),
                "selected_account" => ctx.state.selected_account.clone().unwrap_or_default(),
                _ => ctx.config.get_key(&key)?,
            };
            if ctx.json {
                println!("{}", json!({ "key": key, "value": val }));
            } else {
                println!("{val}");
            }
            Ok(())
        }
        ConfigCommands::Set { key, value } => {
            let updated_val = match key.as_str() {
                "selected_instance" => {
                    let trimmed = value.trim();
                    ctx.state.selected_instance = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                    ctx.state.save(&ctx.paths.state_file())?;
                    ctx.state.selected_instance.clone().unwrap_or_default()
                }
                "selected_account" => {
                    let trimmed = value.trim();
                    let summaries = ctx.accounts.list_summaries()?;
                    if !summaries.iter().any(|a| a.username == trimmed) {
                        return Err(WmlError::Account(format!(
                            "Authenticated account '{trimmed}' not found; sign in first with `wml auth login`"
                        )));
                    }
                    ctx.state.selected_account = Some(trimmed.to_string());
                    ctx.state.save(&ctx.paths.state_file())?;
                    trimmed.to_string()
                }
                _ => {
                    ctx.config = Config::update_key_in_file(
                        &ctx.paths.config_file(),
                        &key,
                        &value,
                        ctx.resolved.language,
                    )?;
                    ctx.config.get_key(&key)?
                }
            };
            if ctx.json {
                println!("{}", json!({ "key": key, "value": updated_val }));
            } else {
                println!("Updated {key} = {updated_val}");
            }
            Ok(())
        }
        ConfigCommands::Reset => {
            ctx.config = Config::default();
            ctx.config
                .save_with_comments(&ctx.paths.config_file(), ctx.resolved.language)?;
            if ctx.json {
                println!("{}", json!({ "reset": true }));
            } else {
                println!("Configuration reset to defaults.");
            }
            Ok(())
        }
        ConfigCommands::Path => {
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "config_file": ctx.paths.config_file(),
                        "state_file": ctx.paths.state_file(),
                        "data_dir": ctx.paths.data_dir,
                        "cache_dir": ctx.paths.cache_dir,
                        "logs_dir": ctx.paths.logs_dir,
                        "secrets_dir": ctx.paths.secrets_dir,
                        "runtimes_dir": ctx.paths.runtimes_dir(),
                    })
                );
            } else {
                println!("Config File  : {}", ctx.paths.config_file().display());
                println!("State File   : {}", ctx.paths.state_file().display());
                println!("Data Dir     : {}", ctx.paths.data_dir.display());
                println!("Cache Dir    : {}", ctx.paths.cache_dir.display());
                println!("Logs Dir     : {}", ctx.paths.logs_dir.display());
                println!("Secrets Dir  : {}", ctx.paths.secrets_dir.display());
                println!("Runtimes Dir : {}", ctx.paths.runtimes_dir().display());
            }
            Ok(())
        }
    }
}

async fn handle_java(action: JavaCommands, ctx: &mut AppContext) -> Result<()> {
    let zh = is_zh();
    match action {
        JavaCommands::Ls => {
            let discovered = discover_all_javas(&ctx.paths);
            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&discovered)
                        .map_err(|e| WmlError::json("serializing Java runtimes", e))?
                );
            } else if discovered.is_empty() {
                println!(
                    "{}",
                    tr(
                        "No Java runtimes discovered locally or in WML managed runtimes.",
                        "未检测到 WML 托管运行时或本机已安装的 Java。"
                    )
                );
                eprintln!(
                    "{}",
                    tr(
                        "Hint: Run `wml java install 21` to install the official Mojang Java 21 runtime.",
                        "提示: 运行 `wml java install 21` 下载安装 Mojang 官方 Java 21 运行时。"
                    )
                );
            } else {
                println!(
                    "{:<10} {:<20} {:<6} {:<16} PATH",
                    "SOURCE", "COMPONENT", "MAJOR", "VERSION"
                );
                for rt in discovered {
                    let source_label = match rt.source {
                        JavaSource::Managed => tr("managed", "官方托管"),
                        JavaSource::System => tr("system", "系统本机"),
                    };
                    let comp = rt.component.as_deref().unwrap_or("-");
                    println!(
                        "{:<10} {:<20} {:<6} {:<16} {}",
                        source_label,
                        comp,
                        rt.major_version,
                        rt.raw_version,
                        rt.path.display()
                    );
                }
            }
            Ok(())
        }
        JavaCommands::Install { spec } => {
            let downloader = ctx.downloader()?;
            let sink = ctx.sink(3);
            let comp = resolve_component_for_spec(&spec)?;
            sink.header(if zh {
                format!("安装 Mojang 官方 Java 运行时: {comp}")
            } else {
                format!("Installing official Mojang Java runtime: {comp}")
            });
            let (record, probed) =
                install_official_java_runtime(&spec, &ctx.paths, &downloader, &sink).await?;
            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "component": record.component,
                        "major_version": probed.major_version,
                        "raw_version": probed.raw_version,
                        "platform": record.platform,
                        "path": probed.path,
                    }))
                    .map_err(|e| WmlError::json("serializing installed Java runtime", e))?
                );
            } else {
                sink.finish(if zh {
                    format!(
                        "已安装官方 Java 运行时 '{}' (Java {})",
                        record.component, probed.raw_version
                    )
                } else {
                    format!(
                        "installed official Java runtime '{}' (Java {})",
                        record.component, probed.raw_version
                    )
                });
                println!("Java: {} ({})", probed.path.display(), probed.raw_version);
            }
            Ok(())
        }
        JavaCommands::Use { spec } => {
            ctx.config = Config::update_key_in_file(
                &ctx.paths.config_file(),
                "java.selection",
                &spec,
                ctx.resolved.language,
            )?;
            let updated = ctx.config.java.selection.clone();
            if ctx.json {
                println!("{}", json!({ "java_selection": updated }));
            } else if zh {
                println!("已更新全局默认 Java 模板为: {updated}");
            } else {
                println!("Updated default Java template: {updated}");
            }
            Ok(())
        }
        JavaCommands::Rm { spec, yes } => {
            let comp = resolve_component_for_spec(&spec)?;
            if !yes {
                confirm_destructive(&if zh {
                    format!("确认移除 WML 托管的官方 Java 运行时 '{comp}' 吗？")
                } else {
                    format!("Remove WML-managed official Java runtime '{comp}'?")
                })?;
            }
            let (removed_comp, removed_dir) = remove_managed_runtime(&ctx.paths, &spec)?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "removed": removed_comp,
                        "path": removed_dir,
                    })
                );
            } else if zh {
                println!("已移除托管 Java 运行时 '{removed_comp}'。");
            } else {
                println!("Removed managed Java runtime '{removed_comp}'.");
            }
            Ok(())
        }
    }
}

fn handle_instance(action: InstanceCommands, ctx: &mut AppContext) -> Result<()> {
    let zh = is_zh();
    match action {
        InstanceCommands::Ls => handle_list_local(ctx),
        InstanceCommands::Info { instance } | InstanceCommands::Config { instance } => {
            handle_info(instance.as_deref(), ctx)
        }
        InstanceCommands::Use { instance } => handle_use_instance(&instance, ctx),
        InstanceCommands::Rm { instance, yes } => handle_remove(&instance, yes, ctx),
        InstanceCommands::Alias { action } => handle_alias(action, ctx),
        InstanceCommands::Set {
            instance,
            java,
            java_auto_download,
            memory,
            min_memory,
            jvm_args,
            width,
            height,
            fullscreen,
            isolate,
        } => {
            if java.is_none()
                && java_auto_download.is_none()
                && memory.is_none()
                && min_memory.is_none()
                && jvm_args.is_none()
                && width.is_none()
                && height.is_none()
                && fullscreen.is_none()
                && isolate.is_none()
            {
                return Err(WmlError::Config(if zh {
                    "请至少指定一个要修改的选项（例如 `--java 21`、`--memory 4096`、`--jvm-args \"-XX:+UseG1GC\"`、`--width 1280` 或 `--isolate true`）。"
                        .into()
                } else {
                    "Specify at least one setting to update (e.g. `--java 21`, `--memory 4096`, `--jvm-args \"-XX:+UseG1GC\"`, `--width 1280`, or `--isolate true`)."
                        .into()
                }));
            }

            let parsed_auto_dl = parse_inherit_bool("java-auto-download", java_auto_download.as_deref())?;
            let parsed_memory = parse_inherit_u32("memory", memory.as_deref(), 256)?;
            let parsed_min_memory = parse_inherit_u32("min-memory", min_memory.as_deref(), 64)?;
            let parsed_width = parse_inherit_u32("width", width.as_deref(), 1)?;
            let parsed_height = parse_inherit_u32("height", height.as_deref(), 1)?;
            let parsed_fullscreen = parse_inherit_bool("fullscreen", fullscreen.as_deref())?;
            let parsed_jvm_args = jvm_args.as_deref().map(|raw| {
                let t = raw.trim();
                if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(t.split_whitespace().map(str::to_string).collect::<Vec<_>>())
                }
            });

            let inst_name = ctx.registry.resolve(&instance)?.name.clone();
            let inst_default_iso = ctx.registry.get(&inst_name)?.isolated;
            let cfg_path = ctx.registry.get(&inst_name)?.instance_config_path(&ctx.paths);

            let updated_cfg = InstanceConfig::patch_file(
                &cfg_path,
                &InstanceConfigPatch {
                    java_selection: java.clone(),
                    java_auto_download: parsed_auto_dl,
                    max_memory_mb: parsed_memory,
                    min_memory_mb: parsed_min_memory,
                    extra_jvm_args: parsed_jvm_args,
                    isolated: isolate,
                    window_width: parsed_width,
                    window_height: parsed_height,
                    fullscreen: parsed_fullscreen,
                },
                &ctx.config,
                inst_default_iso,
                ctx.resolved.language,
            )?;

            if let Ok(entry) = ctx.registry.get_mut(&inst_name) {
                if let Some(j) = &java {
                    let norm = j.trim();
                    if norm.is_empty() || norm.eq_ignore_ascii_case("auto") {
                        entry.java = None;
                        entry.java_path = None;
                    } else {
                        entry.java = Some(norm.to_string());
                        entry.java_path = match JavaPreference::parse(norm) {
                            JavaPreference::Path(p) => Some(p),
                            _ => None,
                        };
                    }
                }
                if let Some(m) = parsed_memory {
                    entry.max_memory_mb = m;
                }
                if let Some(iso) = isolate {
                    entry.isolated = iso;
                }
            }
            ctx.registry.save(&ctx.paths.instances_file())?;

            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "instance": inst_name,
                        "config_file": cfg_path,
                        "config": updated_cfg,
                    }))
                    .map_err(|e| WmlError::json("serializing instance config", e))?
                );
            } else if zh {
                println!(
                    "已更新实例 '{}' 配置 ({}): java.selection = {}",
                    inst_name,
                    cfg_path.display(),
                    updated_cfg.java.selection
                );
            } else {
                println!(
                    "Updated instance '{}' config ({}): java.selection = {}",
                    inst_name,
                    cfg_path.display(),
                    updated_cfg.java.selection
                );
            }
            Ok(())
        }
    }
}

fn parse_inherit_bool(flag: &str, raw: Option<&str>) -> Result<Option<Option<bool>>> {
    let Some(s) = raw else { return Ok(None) };
    match s.trim().to_ascii_lowercase().as_str() {
        "inherit" | "default" | "none" | "" => Ok(Some(None)),
        "true" | "1" | "yes" | "on" => Ok(Some(Some(true))),
        "false" | "0" | "no" | "off" => Ok(Some(Some(false))),
        _ => Err(WmlError::Config(format!(
            "{flag} must be true, false, or inherit (got '{s}')"
        ))),
    }
}

fn parse_inherit_u32(flag: &str, raw: Option<&str>, min: u32) -> Result<Option<Option<u32>>> {
    let Some(s) = raw else { return Ok(None) };
    let t = s.trim().to_ascii_lowercase();
    if t.is_empty() || t == "inherit" || t == "none" || t == "default" {
        return Ok(Some(None));
    }
    let val: u32 = t
        .parse()
        .map_err(|_| WmlError::Config(format!("{flag} must be an integer or 'inherit', got '{s}'")))?;
    if val < min {
        return Err(WmlError::Config(format!("{flag} must be at least {min}")));
    }
    Ok(Some(Some(val)))
}

fn handle_logs(action: LogsCommands, ctx: &AppContext) -> Result<()> {
    match action {
        LogsCommands::Ls => {
            let mut bundles = collect_files_with_ext(&ctx.paths.logs_dir, "zip");
            let mut sessions = collect_files_with_ext(&ctx.paths.sessions_log_dir(), "log");
            bundles.sort();
            bundles.reverse();
            sessions.sort();
            sessions.reverse();

            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "bundles": bundles,
                        "session_logs": sessions,
                    }))
                    .map_err(|e| WmlError::json("serializing log list", e))?
                );
            } else {
                println!("Error Bundles ({}):", ctx.paths.logs_dir.display());
                if bundles.is_empty() {
                    println!("  (none)");
                } else {
                    for p in bundles.iter().take(20) {
                        println!("  {}", p.display());
                    }
                }
                println!(
                    "\nSession Logs ({}):",
                    ctx.paths.sessions_log_dir().display()
                );
                if sessions.is_empty() {
                    println!("  (none)");
                } else {
                    for p in sessions.iter().take(20) {
                        println!("  {}", p.display());
                    }
                }
            }
            Ok(())
        }
        LogsCommands::Export { output, instance } => {
            let inst_query = instance.or_else(|| ctx.state.selected_instance.clone());
            let inst_obj = inst_query
                .as_deref()
                .and_then(|q| ctx.registry.resolve(q).ok());

            let sessions_dir = ctx.paths.sessions_log_dir();
            let latest_stdout = find_latest_matching(&sessions_dir, "-stdout.log");
            let latest_stderr = find_latest_matching(&sessions_dir, "-stderr.log");

            let bundle = create_error_bundle(
                &ctx.paths.logs_dir,
                output.as_deref(),
                &BundleInput {
                    instance_name: inst_obj.map(|i| i.name.clone()).or(inst_query),
                    minecraft_version: inst_obj.map(|i| i.minecraft_version.clone()),
                    loader: inst_obj.map(|i| i.loader.to_string()),
                    launcher_log: Some(ctx.log_session.session_log_path.clone()),
                    game_stdout_log: latest_stdout,
                    game_stderr_log: latest_stderr,
                    game_dir: inst_obj.map(|i| i.game_dir(&ctx.paths, ctx.config.isolate_versions)),
                    ..Default::default()
                },
            )?;

            if ctx.json {
                println!("{}", json!({ "bundle_path": bundle }));
            } else {
                println!("Exported diagnostic log bundle: {}", bundle.display());
            }
            Ok(())
        }
        LogsCommands::Clean { yes } => {
            if !yes {
                confirm_destructive(&format!(
                    "Delete archived log bundles and old session logs in '{}'?",
                    ctx.paths.logs_dir.display()
                ))?;
            }
            let mut removed = 0usize;
            for p in collect_files_with_ext(&ctx.paths.logs_dir, "zip") {
                if fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
            for p in collect_files_with_ext(&ctx.paths.sessions_log_dir(), "log") {
                if p != ctx.log_session.session_log_path && fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
            if ctx.json {
                println!("{}", json!({ "removed_files": removed }));
            } else {
                println!("Cleaned {removed} log files.");
            }
            Ok(())
        }
    }
}

fn format_loader(kind: LoaderKind, version: Option<&str>) -> String {
    match version {
        Some(v) if kind != LoaderKind::Vanilla => format!("{kind} {v}"),
        _ => kind.to_string(),
    }
}

fn confirm_destructive(prompt: &str) -> Result<()> {
    if !io::stdin().is_terminal() {
        return Err(WmlError::Config(
            "Refusing destructive operation in non-interactive mode without `--yes`.".into(),
        ));
    }
    eprint!("{prompt} [y/N]: ");
    let _ = io::stderr().flush();
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim().to_ascii_lowercase();
    if trimmed == "y" || trimmed == "yes" {
        Ok(())
    } else {
        Err(WmlError::Cancelled)
    }
}

fn collect_files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
                    .unwrap_or(false)
        })
        .collect()
}

fn find_latest_matching(dir: &Path, suffix: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .map(|n| n.to_string_lossy().ends_with(suffix))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files.pop()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_archive_vs_version_targets_accurately() {
        assert!(is_local_archive_target("pack.mrpack"));
        assert!(is_local_archive_target("downloads/modpack.zip"));
        assert!(is_local_archive_target("extras.tar.gz"));
        assert!(is_local_archive_target("bundle.7z"));
        assert!(!is_local_archive_target("1.21.4"));
        assert!(!is_local_archive_target("latest"));
        assert!(!is_local_archive_target("b1.7.3"));
    }
}
