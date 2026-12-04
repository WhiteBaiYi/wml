use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde_json::json;

use crate::auth::{login_microsoft_device_code, refresh_microsoft_account, resolve_client_id};
use crate::cli::args::{
    AccountCommands, AliasCommands, Cli, Commands, ConfigCommands, LaunchArgs, LogsCommands,
    ModpackCommands,
};
use crate::config::{Config, StoragePaths};
use crate::download::{Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::launch::{build_launch_plan, resolve_java, run_minecraft, BuildLaunchOptions, RunOptions};
use crate::loader::{install_instance, install_step_count, list_loader_versions, InstallRequest};
use crate::logging::bundle::{create_error_bundle, redact_sensitive_args, BundleInput};
use crate::logging::LogSession;
use crate::minecraft::{
    InstallState, InstanceRegistry, LoaderKind, VersionFilter, VersionManifest, VersionMetadata,
};
use crate::modpack::{inspect_modpack, install_modpack, ModpackInstallOptions};
use crate::ui::StepReporter;

pub struct AppContext {
    pub paths: StoragePaths,
    pub config: Config,
    pub registry: InstanceRegistry,
    pub log_session: LogSession,
    pub json: bool,
    pub quiet: bool,
    pub no_color: bool,
}

impl AppContext {
    pub fn downloader(&self) -> Result<Downloader> {
        Downloader::new(self.config.max_concurrent_downloads)
    }

    pub fn mirror(&self, cli_override: Option<crate::config::DownloadSource>) -> MirrorConfig {
        MirrorConfig::new(cli_override.unwrap_or(self.config.download_source))
    }

    pub fn reporter(&self, total_steps: usize) -> StepReporter {
        StepReporter::new(total_steps, self.quiet || self.json, self.no_color)
    }
}

pub async fn dispatch(cli: Cli, ctx: &mut AppContext) -> Result<()> {
    match cli.command {
        None => {
            // First-run / no default instance selected: running bare `wml` prints helpful usage
            // instead of failing abruptly. Once a default instance is selected, bare `wml` launches it.
            if !cli.quick_launch.has_explicit_launch_flags()
                && ctx.config.selected_instance.is_none()
            {
                if ctx.json {
                    println!(
                        "{}",
                        json!({
                            "selected_instance": null,
                            "hint": crate::i18n::tr(
                                "No default instance is selected yet. Run `wml i 1.21.4 --select` or `wml --help`.",
                                "尚未设置默认实例。可运行 `wml i 1.21.4 --select` 安装并设为默认，或查看下方帮助。"
                            )
                        })
                    );
                } else {
                    if !ctx.quiet {
                        eprintln!(
                            "{}\n",
                            crate::i18n::tr(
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
        Some(Commands::Launch(args)) => handle_launch(&args, ctx).await,
        Some(Commands::Install {
            version,
            name,
            aliases,
            loader,
            loader_version,
            java,
            no_isolate,
            select,
            force,
        }) => {
            let downloader = ctx.downloader()?;
            let mirror = ctx.mirror(cli.mirror);
            let reporter = ctx.reporter(install_step_count(loader));
            let display_name = name
                .as_deref()
                .map(str::to_string)
                .unwrap_or_else(|| match loader {
                    LoaderKind::Vanilla => version.clone(),
                    other => format!("{other}-{version}"),
                });
            reporter.header(&if crate::i18n::is_zh() {
                format!(
                    "开始安装 '{display_name}' (Minecraft {version}, 加载器: {loader}, 镜像源: {})",
                    mirror.source
                )
            } else {
                format!(
                    "Installing '{display_name}' (Minecraft {version}, loader: {loader}, mirror: {})",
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
                &mut ctx.config,
                &mut ctx.registry,
                &downloader,
                &mirror,
                &reporter,
            )
            .await?;

            if ctx.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&instance)
                        .map_err(|e| WmlError::json("serializing installed instance", e))?
                );
            } else {
                reporter.finish(&if crate::i18n::is_zh() {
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
                if ctx.config.selected_instance.as_deref() == Some(instance.name.as_str()) {
                    if crate::i18n::is_zh() {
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
                } else if crate::i18n::is_zh() {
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
        Some(Commands::List {
            remote,
            filter,
            search,
            limit,
        }) => {
            if remote {
                handle_remote_versions(filter, None, None, search.as_deref(), limit, cli.mirror, ctx)
                    .await
            } else {
                handle_list_local(ctx)
            }
        }
        Some(Commands::Versions {
            filter,
            loader,
            mc_version,
            search,
            limit,
        }) => {
            handle_remote_versions(
                filter,
                loader,
                mc_version.as_deref(),
                search.as_deref(),
                limit,
                cli.mirror,
                ctx,
            )
            .await
        }
        Some(Commands::Modpack { action }) => handle_modpack(action, cli.mirror, ctx).await,
        Some(Commands::Alias { action }) => handle_alias(action, ctx),
        Some(Commands::Select { instance }) => {
            let resolved = ctx.registry.resolve(&instance)?.clone();
            ctx.config.selected_instance = Some(resolved.name.clone());
            ctx.config.save(&ctx.paths.config_file())?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "selected_instance": resolved.name,
                        "id": resolved.id,
                        "aliases": resolved.aliases,
                    })
                );
            } else {
                println!(
                    "Selected default instance: {} (ID: {})",
                    resolved.name, resolved.id
                );
            }
            Ok(())
        }
        Some(Commands::Info { instance }) => handle_info(instance.as_deref(), ctx),
        Some(Commands::Remove { instance, yes }) => handle_remove(&instance, yes, ctx),
        Some(Commands::Account { action }) => handle_account(action, ctx).await,
        Some(Commands::Config { action }) => handle_config(action, ctx),
        Some(Commands::Logs { action }) => handle_logs(action, ctx),
    }
}

async fn handle_launch(args: &LaunchArgs, ctx: &mut AppContext) -> Result<()> {
    let target_query = match &args.instance {
        Some(q) => q.clone(),
        None => ctx
            .config
            .selected_instance
            .clone()
            .ok_or(WmlError::NoSelectedInstance)?,
    };

    let instance = ctx.registry.resolve(&target_query)?.clone();
    if instance.state != InstallState::Ready {
        return Err(WmlError::Launch(if crate::i18n::is_zh() {
            format!(
                "实例 '{}' (ID: {}) 尚未安装完成（当前状态：{}），无法启动。请重新运行安装命令继续修复，或运行 `wml rm {}` 清理残留文件。",
                instance.name, instance.id, instance.state, instance.id
            )
        } else {
            format!(
                "instance '{}' (ID: {}) is incomplete (state: {}) and cannot be launched. Re-run install to resume, or run `wml rm {}` to clean it up.",
                instance.name, instance.id, instance.state, instance.id
            )
        }));
    }

    // Mandatory authentication and game ownership verification gate before launch.
    let mut account = ctx.config.active_account()?.clone();
    if !account.is_token_valid() {
        let client_id = resolve_client_id(ctx.config.msa_client_id.as_deref())?;
        let reporter = ctx.reporter(1);
        let spin = reporter.spinner(crate::i18n::tr(
            "Refreshing account session & verifying game ownership...",
            "正在刷新登录令牌并校验正版游戏所有权...",
        ));
        let refreshed_res = refresh_microsoft_account(&client_id, &account.refresh_token).await;
        spin.finish_and_clear();
        let refreshed = refreshed_res?;
        ctx.config.upsert_account(refreshed.clone());
        ctx.config.save(&ctx.paths.config_file())?;
        account = refreshed;
    }

    let version_json_path = instance.version_json_path(&ctx.paths);
    let version_meta = VersionMetadata::load_file(&version_json_path)?;

    let explicit_java = args
        .java
        .as_deref()
        .or(instance.java_path.as_deref())
        .or(ctx.config.java_path.as_deref());
    let java = resolve_java(explicit_java, version_meta.required_java_major())?;

    let isolate_override = if args.no_isolate { Some(false) } else { None };
    let plan = build_launch_plan(&BuildLaunchOptions {
        instance: &instance,
        version: &version_meta,
        paths: &ctx.paths,
        config: &ctx.config,
        account: &account,
        isolate_override,
        memory_override_mb: args.memory,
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

    let with_log = if args.with_log {
        true
    } else if args.no_log {
        false
    } else {
        ctx.config.show_game_log
    };

    if let Ok(entry) = ctx.registry.get_mut(&instance.name) {
        entry.last_played = Some(Utc::now());
        let _ = ctx.registry.save(&ctx.paths.instances_file());
    }

    let outcome = run_minecraft(&RunOptions {
        instance: &instance,
        java: &java,
        plan: &plan,
        paths: &ctx.paths,
        log_session: &ctx.log_session,
        with_log,
        quiet: ctx.quiet,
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
    let selected = ctx.config.selected_instance.as_deref();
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
            crate::i18n::tr("No instances installed yet.", "尚未安装任何实例。")
        );
        eprintln!(
            "{}",
            crate::i18n::tr(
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
    if crate::i18n::is_zh() {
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
    mirror_override: Option<crate::config::DownloadSource>,
    ctx: &AppContext,
) -> Result<()> {
    let downloader = ctx.downloader()?;
    let mirror = ctx.mirror(mirror_override);
    let reporter = ctx.reporter(1);

    if let Some(loader_kind) = loader {
        let mc_ver = mc_version.ok_or_else(|| {
            WmlError::Config(format!(
                "Specify `--mc <version>` when listing {loader_kind} versions (e.g. `wml versions --loader {loader_kind} --mc 1.21.4`)"
            ))
        })?;
        let spin = reporter.spinner(&format!(
            "Fetching {loader_kind} versions for Minecraft {mc_ver}..."
        ));
        let res = list_loader_versions(loader_kind, mc_ver, &downloader, &mirror).await;
        spin.finish_and_clear();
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

    let spin = reporter.spinner(&format!(
        "Fetching Minecraft version manifest ({})...",
        mirror.source
    ));
    let manifest_res = VersionManifest::fetch(&downloader, &mirror).await;
    spin.finish_and_clear();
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

async fn handle_modpack(
    action: ModpackCommands,
    mirror_override: Option<crate::config::DownloadSource>,
    ctx: &mut AppContext,
) -> Result<()> {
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
                    println!("Loader         : {}", format_loader(l, info.loader_version.as_deref()));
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
            let downloader = ctx.downloader()?;
            let mirror = ctx.mirror(mirror_override);
            let reporter = ctx.reporter(9);
            reporter.header(&format!(
                "Installing archive '{}' (mirror: {})",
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
                &mut ctx.config,
                &mut ctx.registry,
                &downloader,
                &mirror,
                &reporter,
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
                reporter.finish(&format!(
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
        AliasCommands::Remove { alias } => {
            let owner = ctx.registry.remove_alias(&alias)?;
            ctx.registry.save(&ctx.paths.instances_file())?;
            if ctx.json {
                println!("{}", json!({ "removed_alias": alias, "instance": owner }));
            } else {
                println!("Removed alias '{alias}' from '{owner}'.");
            }
            Ok(())
        }
        AliasCommands::List { instance } => {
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
            .config
            .selected_instance
            .clone()
            .ok_or(WmlError::NoSelectedInstance)?,
    };
    let inst = ctx.registry.resolve(&target)?;
    let dir = inst.instance_dir(&ctx.paths);
    let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);

    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "instance": inst,
                "selected": ctx.config.selected_instance.as_deref() == Some(inst.name.as_str()),
                "instance_dir": dir,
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
        println!("Isolated    : {}", inst.isolated);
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
    if ctx.config.selected_instance.as_deref() == Some(inst.name.as_str()) {
        ctx.config.selected_instance = ctx
            .registry
            .list_by_id()
            .first()
            .map(|i| i.name.clone());
        ctx.config.save(&ctx.paths.config_file())?;
    }

    if ctx.json {
        println!("{}", json!({ "removed": inst.name, "id": inst.id }));
    } else {
        println!("Removed instance '{}' (ID: {}).", inst.name, inst.id);
    }
    Ok(())
}

async fn handle_account(action: AccountCommands, ctx: &mut AppContext) -> Result<()> {
    let zh = crate::i18n::is_zh();
    match action {
        AccountCommands::Login => {
            let client_id = resolve_client_id(ctx.config.msa_client_id.as_deref())?;
            let account = login_microsoft_device_code(&client_id).await?;
            ctx.config.upsert_account(account.clone());
            ctx.config.save(&ctx.paths.config_file())?;
            if ctx.json {
                println!(
                    "{}",
                    json!({
                        "username": account.username,
                        "uuid": account.uuid,
                        "ownership_verified": account.ownership_verified,
                        "expires_at": account.expires_at,
                    })
                );
            } else if zh {
                println!(
                    "登录并校验正版所有权成功: {} (UUID: {})",
                    account.username, account.uuid
                );
            } else {
                println!(
                    "Signed in and verified game ownership: {} (UUID: {})",
                    account.username, account.uuid
                );
            }
            Ok(())
        }
        AccountCommands::Refresh => {
            let active = ctx.config.active_account()?.clone();
            let client_id = resolve_client_id(ctx.config.msa_client_id.as_deref())?;
            let refreshed = refresh_microsoft_account(&client_id, &active.refresh_token).await?;
            ctx.config.upsert_account(refreshed.clone());
            ctx.config.save(&ctx.paths.config_file())?;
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
        AccountCommands::Status => match ctx.config.active_account() {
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
                    eprintln!("提示: 请运行 `wml cfg set msa_client_id <CLIENT_ID>` 并执行 `wml acc login`。");
                } else {
                    println!("Not signed in.");
                    eprintln!("Hint: Run `wml cfg set msa_client_id <CLIENT_ID>` and `wml acc login`.");
                }
                Ok(())
            }
        },
        AccountCommands::List => {
            let active = ctx.config.selected_account.as_deref();
            if ctx.json {
                let items: Vec<_> = ctx
                    .config
                    .accounts
                    .iter()
                    .map(|a| {
                        json!({
                            "username": a.username,
                            "uuid": a.uuid,
                            "ownership_verified": a.ownership_verified,
                            "token_valid": a.is_token_valid(),
                            "expires_at": a.expires_at,
                            "selected": active == Some(a.username.as_str()),
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items)
                        .map_err(|e| WmlError::json("serializing accounts", e))?
                );
            } else if ctx.config.accounts.is_empty() {
                println!(
                    "{}",
                    crate::i18n::tr(
                        "No authenticated accounts saved.",
                        "尚未保存任何已认证账号。"
                    )
                );
                eprintln!(
                    "{}",
                    crate::i18n::tr(
                        "Hint: Run `wml acc login` to sign in and verify game ownership.",
                        "提示: 运行 `wml acc login` 完成正版登录与所有权校验。"
                    )
                );
            } else {
                println!("{:<2} {:<18} {:<10} UUID", "", "USERNAME", "STATUS");
                for a in &ctx.config.accounts {
                    let mark = if active == Some(a.username.as_str()) {
                        "*"
                    } else {
                        ""
                    };
                    let status = if a.is_token_valid() {
                        crate::i18n::tr("verified", "已认证")
                    } else {
                        crate::i18n::tr("expired", "需刷新")
                    };
                    println!("{:<2} {:<18} {:<10} {}", mark, a.username, status, a.uuid);
                }
            }
            Ok(())
        }
        AccountCommands::Select { username } => {
            ctx.config.set_key("selected_account", &username)?;
            ctx.config.save(&ctx.paths.config_file())?;
            if ctx.json {
                println!("{}", json!({ "selected_account": username }));
            } else if zh {
                println!("已切换当前账号: {username}");
            } else {
                println!("Selected account: {username}");
            }
            Ok(())
        }
        AccountCommands::Remove { username } => {
            let before = ctx.config.accounts.len();
            ctx.config.accounts.retain(|a| a.username != username);
            if ctx.config.accounts.len() == before {
                return Err(WmlError::Account(format!("Account '{username}' not found")));
            }
            if ctx.config.selected_account.as_deref() == Some(username.as_str()) {
                ctx.config.selected_account =
                    ctx.config.accounts.first().map(|a| a.username.clone());
            }
            ctx.config.save(&ctx.paths.config_file())?;
            if ctx.json {
                println!("{}", json!({ "removed": username }));
            } else if zh {
                println!("已移除账号 '{username}'。");
            } else {
                println!("Removed account '{username}'.");
            }
            Ok(())
        }
    }
}

fn handle_config(action: ConfigCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        ConfigCommands::Show => {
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
            let val = ctx.config.get_key(&key)?;
            if ctx.json {
                println!("{}", json!({ "key": key, "value": val }));
            } else {
                println!("{val}");
            }
            Ok(())
        }
        ConfigCommands::Set { key, value } => {
            ctx.config.set_key(&key, &value)?;
            ctx.config.save(&ctx.paths.config_file())?;
            if ctx.json {
                println!("{}", json!({ "key": key, "value": ctx.config.get_key(&key)? }));
            } else {
                println!("Updated {key} = {}", ctx.config.get_key(&key)?);
            }
            Ok(())
        }
        ConfigCommands::Reset => {
            ctx.config = Config::default();
            ctx.config.save(&ctx.paths.config_file())?;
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
                        "data_dir": ctx.paths.data_dir,
                        "cache_dir": ctx.paths.cache_dir,
                        "logs_dir": ctx.paths.logs_dir,
                    })
                );
            } else {
                println!("Config File : {}", ctx.paths.config_file().display());
                println!("Data Dir    : {}", ctx.paths.data_dir.display());
                println!("Cache Dir   : {}", ctx.paths.cache_dir.display());
                println!("Logs Dir    : {}", ctx.paths.logs_dir.display());
            }
            Ok(())
        }
    }
}

fn handle_logs(action: LogsCommands, ctx: &AppContext) -> Result<()> {
    match action {
        LogsCommands::List => {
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
                println!("\nSession Logs ({}):", ctx.paths.sessions_log_dir().display());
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
            let inst_query = instance.or_else(|| ctx.config.selected_instance.clone());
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
