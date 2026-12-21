use std::collections::HashMap;
use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::Serialize;
use wml_core::auth::{
    login_microsoft_device_code, refresh_microsoft_account, resolve_client_id, Account,
    AccountStore,
};
use wml_core::cfg::{
    CommentLocale, Config, DownloadSource, EnvOverrides, InstanceConfig, InstanceConfigPatch,
    JavaPreference, LaunchCliOverrides, LaunchConfig, LauncherState, NativeLibsPatch,
    QuickPlayPatch, ResolvedConfig, StoragePaths,
};
use wml_core::download::{DownloadConfig, Downloader, MirrorConfig};
use wml_core::error::{Result, WmlError};
use wml_core::inst::{
    add_content_packs, add_mods, add_server, backup_world, build_launch_plan, check_loader_upgrade,
    ensure_version_files, export_mrpack, find_world, identify_untracked_mods, install_instance,
    install_modpack, install_step_count, list_content_packs, list_installed_mods,
    list_loader_versions, list_servers, list_worlds, remove_content_pack, remove_mod,
    remove_server, remove_world, run_minecraft, search_content_packs_page,
    search_modrinth_mods_page, set_content_pack_enabled, set_mod_enabled,
    summarize_instance_content, sync_pending_mods, update_mods, upgrade_instance_loader,
    user_downloads_dir, BuildLaunchOptions, ContentPackKind, InstallRequest, InstallState,
    Instance, InstanceRegistry, LoaderKind, ModSearchPage, ModpackInstallOptions,
    MrpackExportOptions, NativeLibOverride, PendingModsChecklist, RunOptions, VersionManifest,
    VersionMetadata, PENDING_MODS_FILENAME,
};
use wml_core::java::{
    discover_all_javas, install_official_java_runtime, lookup_local_or_managed_java,
    remove_managed_runtime, resolve_java_smart, JavaResolveRequest, JavaRuntime, LocalJavaLookup,
};
use wml_core::log::{
    bundle::{create_error_bundle, BundleInput},
    clean_old_logs, list_logs, LogSession,
};
use wml_core::protocol::CoreResponse;
use wml_core::tools::{build_banner, run_doctor};

use crate::cli::args::{
    AuthCommands, CfgCommands, Cli, Commands, DownloadArgs, InstAliasCommands, InstCommands,
    JavaCommands, LaunchArgs, LogCommands, ModCommands, PackCommands, ServerCommands,
    ToolsCommands, WorldCommands,
};
use crate::cli::init_wizard::{prompt_line, prompt_yes_no, run_init_wizard};
use crate::i18n::{current_language, is_zh, tr};
use crate::render::{
    emit_response, render_pending_mods_table, AuthAccountRow, AuthInfoData, AuthListData,
    AuthMutationData, CfgInitData, CfgKeyData, CfgListData, CfgPathsData, CfgResetData,
    HumanRender, InstAddData, InstAliasListData, InstAliasMutationData, InstAliasRow, InstInfoData,
    InstListData, InstListItem, InstRemoveData, InstRunData, InstSetData, InstUpdateData,
    InstUseData, JavaAddData, JavaListData, JavaRemoveData, JavaUseData, LogCleanData,
    LogExportData, LogListData, ModAddData, ModFixData, ModListData, ModMutationData,
    ModUpdateData, PackAddData, PackListData, PackMutationData, ServerListData,
    ServerMutationData, WorldExportData, WorldInfoData, WorldListData, WorldRemoveData,
};
use crate::ui::progress::IndicatifEventSink;
use crate::ui::style::{
    clean_and_truncate_display, clear_screen_in_place, format_compact_downloads, pad_display_width,
    Theme,
};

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
    pub verbose: u8,
}

impl AppContext {
    pub fn mirror(&self) -> MirrorConfig {
        MirrorConfig::new(DownloadSource::Official)
    }

    pub fn downloader(&self) -> Result<Downloader> {
        self.downloader_with(DownloadArgs::default())
    }

    pub fn downloader_with(&self, ovr: DownloadArgs) -> Result<Downloader> {
        Downloader::with_config(DownloadConfig {
            concurrency: ovr.concurrency.unwrap_or(self.resolved.max_concurrent_downloads),
            connect_timeout_secs: self.resolved.connect_timeout_secs,
            read_timeout_secs: ovr.timeout.unwrap_or(self.resolved.read_timeout_secs),
            max_retries: self.resolved.download_retries as usize,
        })
    }

    pub fn sink(&self, total_steps: usize) -> IndicatifEventSink {
        IndicatifEventSink::new(
            total_steps,
            self.quiet || self.json,
            self.no_color || self.env.no_color,
            self.resolved.progress_slots,
            self.verbose,
        )
    }

    pub fn comment_locale(&self) -> CommentLocale {
        current_language().into()
    }

    pub fn theme(&self) -> Theme {
        Theme::stdout(self.no_color || self.env.no_color)
    }

    fn emit<T: Serialize + HumanRender>(&self, resp: &CoreResponse<T>) {
        emit_response(
            resp,
            self.json,
            self.quiet,
            self.no_color || self.env.no_color,
        );
    }

    fn resolve_target_instance(&self, target: Option<&str>) -> Result<Instance> {
        let trimmed = target.map(str::trim).filter(|s| !s.is_empty());
        match trimmed {
            None => {
                let sel = self
                    .state
                    .selected_instance
                    .as_deref()
                    .ok_or(WmlError::NoSelectedInstance)?;
                Ok(self.registry.resolve(sel)?.clone())
            }
            Some(q) if q.eq_ignore_ascii_case("default") => {
                let sel = self
                    .state
                    .selected_instance
                    .as_deref()
                    .ok_or(WmlError::NoSelectedInstance)?;
                Ok(self.registry.resolve(sel)?.clone())
            }
            Some(q) if q.eq_ignore_ascii_case("latest") => {
                self.registry
                    .instances
                    .values()
                    .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)))
                    .cloned()
                    .ok_or(WmlError::NoSelectedInstance)
            }
            Some(q) => Ok(self.registry.resolve(q)?.clone()),
        }
    }
}

pub async fn dispatch(cli: Cli, ctx: &mut AppContext) -> Result<()> {
    match cli.command {
        None => handle_inst_run(cli.target, cli.launch, ctx).await,
        Some(Commands::Inst { action }) => handle_inst(action, ctx).await,
        Some(Commands::Auth { action }) => handle_auth(action, ctx).await,
        Some(Commands::Cfg { action }) => handle_cfg(action, ctx).await,
        Some(Commands::Java { action }) => handle_java(action, ctx).await,
        Some(Commands::Log { action }) => handle_log(action, ctx),
        Some(Commands::Tools { action }) => handle_tools(action, ctx),
    }
}

// ── 1. inst (i) ──────────────────────────────────────────────────────────────

async fn handle_inst(action: InstCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        InstCommands::Run { target, launch } => handle_inst_run(target, launch, ctx).await,
        InstCommands::Add {
            source,
            name,
            aliases,
            loader,
            loader_version,
            no_isolate,
            java,
            select,
            force,
            into,
            download,
        } => {
            handle_inst_add(
                source,
                name,
                aliases,
                loader.into(),
                loader_version,
                !no_isolate,
                java,
                select,
                force,
                into,
                download,
                ctx,
            )
            .await
        }
        InstCommands::List => handle_inst_list(ctx),
        InstCommands::Info { target } => handle_inst_info(target, ctx),
        InstCommands::Use { target } => handle_inst_use(&target, ctx),
        InstCommands::Set {
            target,
            java,
            java_auto_download,
            max_memory,
            min_memory,
            jvm_args,
            width,
            height,
            fullscreen,
            isolate,
            lwjgl,
            openal,
            qp_world,
            qp_server,
            qp_realms,
            qp_log,
            clear_qp,
        } => handle_inst_set(
            &target,
            java,
            java_auto_download,
            max_memory,
            min_memory,
            jvm_args,
            width,
            height,
            fullscreen,
            isolate,
            lwjgl,
            openal,
            qp_world,
            qp_server,
            qp_realms,
            qp_log,
            clear_qp,
            ctx,
        ),
        InstCommands::Update {
            target,
            loader_version,
            check,
            yes,
            download,
        } => handle_inst_update(target, loader_version, check, yes, download, ctx).await,
        InstCommands::Remove { target, yes } => handle_inst_remove(&target, yes, ctx),
        InstCommands::Search {
            snapshots,
            old,
            loader,
            mc,
            limit,
        } => handle_inst_search(snapshots, old, loader.map(Into::into), mc, limit, ctx).await,
        InstCommands::Alias { action } => handle_inst_alias(action, ctx),
        InstCommands::Export {
            target,
            output,
            name,
            pack_version,
            summary,
            include_local,
            include_saves,
        } => handle_inst_export(
            target,
            output,
            name,
            pack_version,
            summary,
            include_local,
            include_saves,
            ctx,
        ),
        InstCommands::Mod { action } => handle_inst_mod(action, ctx).await,
        InstCommands::World { action } => handle_inst_world(action, ctx),
        InstCommands::Server { action } => handle_inst_server(action, ctx),
        InstCommands::Resourcepack { action } => {
            handle_inst_pack(ContentPackKind::ResourcePack, action, ctx).await
        }
        InstCommands::Shader { action } => {
            handle_inst_pack(ContentPackKind::ShaderPack, action, ctx).await
        }
    }
}

async fn handle_inst_run(
    target: Option<String>,
    launch: LaunchArgs,
    ctx: &mut AppContext,
) -> Result<()> {
    let instance = ctx.resolve_target_instance(target.as_deref())?;
    if instance.state != InstallState::Ready {
        return Err(WmlError::Launch(format!(
            "Instance '{}' is not ready (state: {}). Reinstall with `wml inst add {} --name {} --force`.",
            instance.name, instance.state, instance.minecraft_version, instance.name
        )));
    }

    let inst_cfg = InstanceConfig::load_if_exists(&instance.instance_config_path(&ctx.paths))?;
    let inst_ovr = inst_cfg.as_ref().map(InstanceConfig::to_overrides);
    let cli_ovr = LaunchCliOverrides {
        java: launch.java,
        max_memory_mb: launch.max_memory,
        isolate: if launch.no_isolate { Some(false) } else { None },
        show_game_log: if launch.with_log {
            Some(true)
        } else if launch.no_log {
            Some(false)
        } else {
            None
        },
    };
    let launch_cfg = LaunchConfig::resolve(
        &cli_ovr,
        &ctx.env,
        &instance,
        inst_ovr.as_ref(),
        &ctx.config,
    );

    let version_path = instance.version_json_path(&ctx.paths);
    let version = VersionMetadata::load_file(&version_path)?;

    let account = ensure_valid_account(ctx).await?;

    let required_java = version.required_java_major();
    let required_component = version
        .java_version
        .as_ref()
        .map(|j| j.component.as_str())
        .filter(|s| !s.trim().is_empty());

    let downloader = ctx.downloader()?;
    let sink = ctx.sink(3);
    let java = resolve_java_for_launch(
        &launch_cfg.java_preference,
        required_java,
        required_component,
        launch_cfg.java_auto_download,
        ctx,
        &downloader,
        &sink,
    )
    .await?;

    // Ensure missing libraries / assets / natives are repaired before launching (unless dry-run)
    if !launch.dry_run {
        let game_dir = if launch_cfg.isolate {
            instance.instance_dir(&ctx.paths)
        } else {
            ctx.paths.data_dir.clone()
        };
        let mirror = ctx.mirror();
        ensure_version_files(
            &version,
            &instance.minecraft_version,
            &instance.name,
            &ctx.paths,
            &game_dir,
            &downloader,
            &mirror,
            &sink,
        )
        .await?;
    }

    let plan = build_launch_plan(&BuildLaunchOptions {
        instance: &instance,
        version: &version,
        paths: &ctx.paths,
        launch_config: &launch_cfg,
        account: &account,
    })?;

    if launch.dry_run {
        let mut safe_args = plan.full_args();
        let mut iter = safe_args.iter_mut();
        while let Some(arg) = iter.next() {
            if arg == "--accessToken" || arg == "--session" {
                if let Some(val) = iter.next() {
                    *val = "***REDACTED***".to_string();
                }
            }
        }
        let resp = CoreResponse::ok(
            "inst",
            "run",
            InstRunData {
                instance: instance.name,
                id: instance.id,
                dry_run: true,
                java: java.path,
                java_major: java.major_version,
                working_dir: plan.working_dir,
                exit_code: None,
                stdout_log: None,
                stderr_log: None,
                command_args: safe_args,
            },
        );
        ctx.emit(&resp);
        return Ok(());
    }

    // Record last_played timestamp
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
        with_log: launch_cfg.show_game_log && !ctx.json,
        sink: &sink,
    })
    .await?;

    let resp = CoreResponse::ok(
        "inst",
        "run",
        InstRunData {
            instance: instance.name,
            id: instance.id,
            dry_run: false,
            java: java.path,
            java_major: java.major_version,
            working_dir: plan.working_dir,
            exit_code: Some(outcome.exit_code),
            stdout_log: Some(outcome.stdout_log),
            stderr_log: Some(outcome.stderr_log),
            command_args: Vec::new(),
        },
    );
    ctx.emit(&resp);
    Ok(())
}

async fn ensure_valid_account(ctx: &mut AppContext) -> Result<Account> {
    let acc = ctx
        .accounts
        .active_account(ctx.state.selected_account.as_deref())?;
    if acc.is_token_valid() {
        return Ok(acc);
    }
    let client_id = resolve_client_id(
        ctx.config.msa_client_id.as_deref(),
        ctx.env.msa_client_id.as_deref(),
    )?;
    let refreshed = refresh_microsoft_account(&client_id, &acc.refresh_token).await?;
    let _ = ctx.accounts.save_account(&refreshed)?;
    Ok(refreshed)
}

async fn resolve_java_for_launch(
    preference: &JavaPreference,
    required_major: u32,
    required_component: Option<&str>,
    auto_download: bool,
    ctx: &AppContext,
    downloader: &Downloader,
    sink: &IndicatifEventSink,
) -> Result<JavaRuntime> {
    if auto_download {
        return resolve_java_smart(&JavaResolveRequest {
            preference,
            required_major,
            required_component,
            auto_download: true,
            paths: &ctx.paths,
            downloader: Some(downloader),
            sink,
        })
        .await;
    }

    match lookup_local_or_managed_java(preference, required_major, required_component, &ctx.paths)? {
        LocalJavaLookup::Exact(rt) => Ok(rt),
        LocalJavaLookup::CompatibleFallback {
            runtime,
            target_major,
            suggested_component,
        } => {
            if !ctx.json && !ctx.quiet && io::stdin().is_terminal() {
                let prompt = if is_zh() {
                    format!(
                        "未找到精确匹配的 Java {target_major}（本机可用 Java {}）。是否从 Mojang 官方源下载 Java {target_major} ({suggested_component})？[y/N]: ",
                        runtime.raw_version
                    )
                } else {
                    format!(
                        "Exact Java {target_major} not found (local Java {} available). Download official Mojang Java {target_major} ({suggested_component}) now? [y/N]: ",
                        runtime.raw_version
                    )
                };
                if prompt_yes_no(&prompt, false)? {
                    let (_, rt) = install_official_java_runtime(
                        &suggested_component,
                        &ctx.paths,
                        downloader,
                        sink,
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
            if !ctx.json && !ctx.quiet && io::stdin().is_terminal() {
                let prompt = if is_zh() {
                    format!(
                        "本机未找到 Java {target_major}。是否现在从 Mojang 官方源下载官方 Java {target_major} ({suggested_component})？[Y/n]: "
                    )
                } else {
                    format!(
                        "Java {target_major} was not found locally. Download official Mojang Java {target_major} ({suggested_component}) now? [Y/n]: "
                    )
                };
                if prompt_yes_no(&prompt, true)? {
                    let (_, rt) = install_official_java_runtime(
                        &suggested_component,
                        &ctx.paths,
                        downloader,
                        sink,
                    )
                    .await?;
                    return Ok(rt);
                }
            }
            Err(WmlError::JavaNotFound)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_inst_add(
    source: String,
    name: Option<String>,
    aliases: Vec<String>,
    loader: LoaderKind,
    loader_version: Option<String>,
    isolated: bool,
    java: Option<String>,
    select: bool,
    force: bool,
    into: Option<String>,
    download: DownloadArgs,
    ctx: &mut AppContext,
) -> Result<()> {
    let downloader = ctx.downloader_with(download)?;
    let mirror = ctx.mirror();
    let src_path = Path::new(&source);
    let is_modpack = src_path.is_file()
        || source.to_ascii_lowercase().ends_with(".mrpack")
        || source.to_ascii_lowercase().ends_with(".zip")
        || source.to_ascii_lowercase().ends_with(".tar.gz")
        || source.to_ascii_lowercase().ends_with(".tgz")
        || source.to_ascii_lowercase().ends_with(".7z");

    let (instance, warnings) = if is_modpack {
        let sink = ctx.sink(8);
        install_modpack(
            &ModpackInstallOptions {
                archive_path: src_path,
                instance_name: name.as_deref(),
                aliases: &aliases,
                into_instance: into.as_deref(),
                select_after: select,
                force,
                java_override: java.as_deref(),
                curseforge_api_key: ctx.env.curseforge_api_key.as_deref(),
                comment_locale: ctx.comment_locale(),
            },
            &ctx.paths,
            &ctx.config,
            &mut ctx.state,
            &mut ctx.registry,
            &downloader,
            &mirror,
            &sink,
        )
        .await?
    } else {
        let sink = ctx.sink(install_step_count(loader));
        let inst = install_instance(
            &InstallRequest {
                mc_version: &source,
                instance_name: name.as_deref(),
                aliases: &aliases,
                loader,
                loader_version: loader_version.as_deref(),
                isolated,
                java_override: java.as_deref(),
                select_after: select,
                force,
                comment_locale: ctx.comment_locale(),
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
        (inst, Vec::new())
    };

    // If restricted CurseForge mods remain, guide the user interactively right away.
    let pending_path = instance.instance_dir(&ctx.paths).join(PENDING_MODS_FILENAME);
    let mut pending = PendingModsChecklist::load(&pending_path)?;
    if !pending.items.is_empty()
        && !ctx.json
        && !ctx.quiet
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
    {
        let game_dir = instance.game_dir(&ctx.paths, ctx.config.isolate_versions);
        run_pending_mods_assistant(&instance.name, &game_dir, &pending_path, None, &ctx.theme())
            .await?;
        pending = PendingModsChecklist::load(&pending_path)?;
    }

    let selected = ctx.state.selected_instance.as_deref() == Some(instance.name.as_str());
    let resp = CoreResponse::ok(
        "inst",
        "add",
        InstAddData {
            instance,
            selected,
            warnings,
            pending_mods: pending.items,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

fn handle_inst_list(ctx: &AppContext) -> Result<()> {
    let selected = ctx.state.selected_instance.clone();
    let instances: Vec<InstListItem> = ctx
        .registry
        .list_by_id()
        .into_iter()
        .map(|i| InstListItem {
            id: i.id,
            name: i.name.clone(),
            selected: selected.as_deref() == Some(i.name.as_str()),
            minecraft_version: i.minecraft_version.clone(),
            loader: i.loader,
            loader_version: i.loader_version.clone(),
            state: i.state,
            aliases: i.aliases.clone(),
        })
        .collect();
    let resp = CoreResponse::ok(
        "inst",
        "list",
        InstListData {
            selected,
            instances,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

fn handle_inst_info(target: Option<String>, ctx: &AppContext) -> Result<()> {
    let inst = ctx.resolve_target_instance(target.as_deref())?;
    let inst_dir = inst.instance_dir(&ctx.paths);
    let inst_cfg_path = inst.instance_config_path(&ctx.paths);
    let inst_cfg = InstanceConfig::load_if_exists(&inst_cfg_path)?
        .unwrap_or_else(|| InstanceConfig::from_global_template(&ctx.config, None, inst.isolated));
    let inst_ovr = inst_cfg.to_overrides();
    let launch_cfg = LaunchConfig::resolve(
        &LaunchCliOverrides::default(),
        &ctx.env,
        &inst,
        Some(&inst_ovr),
        &ctx.config,
    );
    let game_dir = if launch_cfg.isolate {
        inst_dir.clone()
    } else {
        ctx.paths.data_dir.clone()
    };
    let content = summarize_instance_content(&game_dir, &inst_dir);
    let pending_mods = PendingModsChecklist::load(&inst_dir.join(PENDING_MODS_FILENAME))
        .map(|p| p.items.len())
        .unwrap_or(0);
    let selected = ctx.state.selected_instance.as_deref() == Some(inst.name.as_str());

    let resp = CoreResponse::ok(
        "inst",
        "info",
        InstInfoData {
            instance: inst,
            selected,
            instance_dir: inst_dir,
            game_dir,
            instance_config_path: inst_cfg_path,
            effective_java: launch_cfg.java_preference.to_string(),
            effective_max_memory_mb: launch_cfg.max_memory_mb,
            effective_min_memory_mb: launch_cfg.min_memory_mb,
            effective_isolated: launch_cfg.isolate,
            instance_config: inst_cfg,
            content,
            pending_mods,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

fn handle_inst_use(target: &str, ctx: &mut AppContext) -> Result<()> {
    let inst = ctx.resolve_target_instance(Some(target))?;
    ctx.state.selected_instance = Some(inst.name.clone());
    ctx.state.save(&ctx.paths.state_file())?;
    let resp = CoreResponse::ok(
        "inst",
        "use",
        InstUseData {
            instance: inst.name,
            id: inst.id,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_inst_set(
    target: &str,
    java: Option<String>,
    java_auto_download: Option<String>,
    max_memory: Option<String>,
    min_memory: Option<String>,
    jvm_args: Option<String>,
    width: Option<String>,
    height: Option<String>,
    fullscreen: Option<String>,
    isolate: Option<bool>,
    lwjgl: Option<String>,
    openal: Option<String>,
    qp_world: Option<String>,
    qp_server: Option<String>,
    qp_realms: Option<String>,
    qp_log: Option<String>,
    clear_qp: bool,
    ctx: &mut AppContext,
) -> Result<()> {
    let inst = ctx.resolve_target_instance(Some(target))?;
    let native_libs = if lwjgl.is_some() || openal.is_some() {
        Some(NativeLibsPatch {
            lwjgl: lwjgl.as_deref().map(NativeLibOverride::parse).transpose()?,
            openal: openal.as_deref().map(NativeLibOverride::parse).transpose()?,
        })
    } else {
        None
    };

    let quick_play = if clear_qp
        || qp_world.is_some()
        || qp_server.is_some()
        || qp_realms.is_some()
        || qp_log.is_some()
    {
        Some(QuickPlayPatch {
            qp_log_file: qp_log.map(|v| parse_nullable_str(&v)),
            qp_world: qp_world.map(|v| parse_nullable_str(&v)),
            qp_server_address: qp_server.map(|v| parse_nullable_str(&v)),
            qp_realms_id: qp_realms.map(|v| parse_nullable_str(&v)),
            clear_all: clear_qp,
        })
    } else {
        None
    };

    let patch = InstanceConfigPatch {
        java_selection: java.clone(),
        java_auto_download: java_auto_download
            .as_deref()
            .map(|v| parse_inheritable_bool("java_auto_download", v))
            .transpose()?,
        max_memory_mb: max_memory
            .as_deref()
            .map(|v| parse_inheritable_u32("max_memory_mb", v))
            .transpose()?,
        min_memory_mb: min_memory
            .as_deref()
            .map(|v| parse_inheritable_u32("min_memory_mb", v))
            .transpose()?,
        extra_jvm_args: jvm_args.as_deref().map(parse_inheritable_args),
        isolated: isolate,
        game_dir: None,
        window_width: width
            .as_deref()
            .map(|v| parse_inheritable_u32("window_width", v))
            .transpose()?,
        window_height: height
            .as_deref()
            .map(|v| parse_inheritable_u32("window_height", v))
            .transpose()?,
        fullscreen: fullscreen
            .as_deref()
            .map(|v| parse_inheritable_bool("fullscreen", v))
            .transpose()?,
        native_libs,
        quick_play,
        ..Default::default()
    };

    if patch.java_selection.is_none()
        && patch.java_auto_download.is_none()
        && patch.max_memory_mb.is_none()
        && patch.min_memory_mb.is_none()
        && patch.extra_jvm_args.is_none()
        && patch.isolated.is_none()
        && patch.window_width.is_none()
        && patch.window_height.is_none()
        && patch.fullscreen.is_none()
        && patch.native_libs.is_none()
        && patch.quick_play.is_none()
    {
        return Err(WmlError::Config(
            "No changes specified. Pass at least one option (run `wml inst set --help`).".into(),
        ));
    }

    let cfg_path = inst.instance_config_path(&ctx.paths);
    let updated = InstanceConfig::patch_file(
        &cfg_path,
        &patch,
        &ctx.config,
        inst.isolated,
        ctx.comment_locale(),
    )?;

    if let Ok(entry) = ctx.registry.get_mut(&inst.name) {
        if let Some(iso) = patch.isolated {
            entry.isolated = iso;
        }
        if let Some(sel) = &patch.java_selection {
            entry.java = if sel.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(sel.clone())
            };
        }
        if let Some(mem) = patch.max_memory_mb {
            entry.max_memory_mb = mem;
        }
        ctx.registry.save(&ctx.paths.instances_file())?;
    }

    let resp = CoreResponse::ok(
        "inst",
        "set",
        InstSetData {
            instance: inst.name,
            config_path: cfg_path,
            config: updated,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

async fn handle_inst_update(
    target: Option<String>,
    loader_version: Option<String>,
    check: bool,
    yes: bool,
    download: DownloadArgs,
    ctx: &mut AppContext,
) -> Result<()> {
    let inst = ctx.resolve_target_instance(target.as_deref())?;
    let downloader = ctx.downloader_with(download)?;
    let mirror = ctx.mirror();
    let info = check_loader_upgrade(&inst, loader_version.as_deref(), &downloader, &mirror).await?;

    if check || info.up_to_date {
        let resp = CoreResponse::ok(
            "inst",
            "update",
            InstUpdateData {
                check_only: true,
                check: Some(info),
                outcome: None,
            },
        );
        ctx.emit(&resp);
        return Ok(());
    }

    if !yes && !ctx.json && io::stdin().is_terminal() {
        let cur = info.current_version.as_deref().unwrap_or("unknown");
        let prompt = if is_zh() {
            format!(
                "将实例 '{}' 的 {} 从 {} 升级到 {}？[Y/n]: ",
                inst.name, inst.loader, cur, info.target_version
            )
        } else {
            format!(
                "Upgrade '{}' {} loader from {} to {}? [Y/n]: ",
                inst.name, inst.loader, cur, info.target_version
            )
        };
        if !prompt_yes_no(&prompt, true)? {
            return Err(WmlError::Cancelled);
        }
    }

    let sink = ctx.sink(5);
    let outcome = upgrade_instance_loader(
        &inst.name,
        Some(&info.target_version),
        &ctx.paths,
        &ctx.config,
        &mut ctx.registry,
        &downloader,
        &mirror,
        &sink,
    )
    .await?;

    let resp = CoreResponse::ok(
        "inst",
        "update",
        InstUpdateData {
            check_only: false,
            check: None,
            outcome: Some(outcome),
        },
    );
    ctx.emit(&resp);
    Ok(())
}

fn handle_inst_remove(target: &str, yes: bool, ctx: &mut AppContext) -> Result<()> {
    let inst = ctx.resolve_target_instance(Some(target))?;
    if !yes && !ctx.json && io::stdin().is_terminal() {
        let prompt = if is_zh() {
            format!(
                "确认永久删除实例 '{}' (ID: {}) 及其目录内全部存档与 Mod？[y/N]: ",
                inst.name, inst.id
            )
        } else {
            format!(
                "Permanently delete instance '{}' (ID: {}) and all its files? [y/N]: ",
                inst.name, inst.id
            )
        };
        if !prompt_yes_no(&prompt, false)? {
            return Err(WmlError::Cancelled);
        }
    }

    let inst_dir = inst.instance_dir(&ctx.paths);
    let removed = ctx.registry.remove(&inst.name)?;
    if inst_dir.exists() {
        fs::remove_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;
    }
    ctx.registry.save(&ctx.paths.instances_file())?;

    if ctx.state.selected_instance.as_deref() == Some(removed.name.as_str()) {
        ctx.state.selected_instance = ctx
            .registry
            .list_by_id()
            .first()
            .map(|i| i.name.clone());
        ctx.state.save(&ctx.paths.state_file())?;
    }

    let resp = CoreResponse::ok(
        "inst",
        "remove",
        InstRemoveData {
            instance: removed.name,
            id: removed.id,
            removed_dir: inst_dir,
        },
    );
    ctx.emit(&resp);
    Ok(())
}

async fn handle_inst_search(
    snapshots: bool,
    old: bool,
    loader: Option<LoaderKind>,
    mc: Option<String>,
    limit: usize,
    ctx: &AppContext,
) -> Result<()> {
    let downloader = ctx.downloader()?;
    let mirror = ctx.mirror();
    let page_size = limit.clamp(1, 50);

    if let Some(loader_kind) = loader {
        let mc_ver = match mc {
            Some(v) => v,
            None => {
                let manifest = VersionManifest::fetch(&downloader, &mirror).await?;
                manifest.latest.release
            }
        };
        let list = list_loader_versions(loader_kind, &mc_ver, &downloader, &mirror).await?;
        if ctx.json {
            let resp = CoreResponse::ok(
                "inst",
                "search",
                serde_json::json!({
                    "kind": "loader",
                    "loader": loader_kind,
                    "minecraft_version": mc_ver,
                    "total": list.len(),
                    "versions": list,
                }),
            );
            println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
            return Ok(());
        }

        let rows: Vec<(String, String, String)> = list
            .into_iter()
            .map(|v| {
                (
                    v.version,
                    if v.stable {
                        if is_zh() { "稳定" } else { "stable" }
                    } else if is_zh() {
                        "测试"
                    } else {
                        "beta"
                    }
                    .to_string(),
                    mc_ver.clone(),
                )
            })
            .collect();
        paginate_local_rows(
            &format!("{loader_kind} · Minecraft {mc_ver}"),
            (
                if is_zh() { "加载器版本" } else { "LOADER VERSION" },
                if is_zh() { "通道" } else { "CHANNEL" },
                "MC",
            ),
            &rows,
            page_size,
            &ctx.theme(),
        )?;
        return Ok(());
    }

    let manifest = VersionManifest::fetch(&downloader, &mirror).await?;
    let filtered: Vec<_> = manifest
        .versions
        .into_iter()
        .filter(|v| match v.version_type.as_str() {
            "release" => true,
            "snapshot" => snapshots,
            "old_beta" | "old_alpha" => old,
            _ => snapshots,
        })
        .collect();

    if ctx.json {
        let resp = CoreResponse::ok(
            "inst",
            "search",
            serde_json::json!({
                "kind": "minecraft",
                "latest_release": manifest.latest.release,
                "latest_snapshot": manifest.latest.snapshot,
                "total": filtered.len(),
                "versions": filtered.iter().take(page_size).collect::<Vec<_>>(),
            }),
        );
        println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
        return Ok(());
    }

    let rows: Vec<(String, String, String)> = filtered
        .into_iter()
        .map(|v| {
            let date = v
                .release_time
                .split('T')
                .next()
                .unwrap_or(&v.release_time)
                .to_string();
            (v.id, v.version_type, date)
        })
        .collect();
    paginate_local_rows(
        &format!(
            "Minecraft ({}: {})",
            if is_zh() { "最新正式版" } else { "latest" },
            manifest.latest.release
        ),
        (
            if is_zh() { "版本" } else { "VERSION" },
            if is_zh() { "类型" } else { "TYPE" },
            if is_zh() { "发布日期" } else { "RELEASED" },
        ),
        &rows,
        page_size,
        &ctx.theme(),
    )
}

fn handle_inst_alias(action: InstAliasCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        InstAliasCommands::Add { target, alias } => {
            let resolved = ctx.resolve_target_instance(Some(&target))?;
            let owner = ctx.registry.add_alias(&resolved.name, &alias)?;
            ctx.registry.save(&ctx.paths.instances_file())?;
            let resp = CoreResponse::ok(
                "inst",
                "alias.add",
                InstAliasMutationData {
                    action: "add".into(),
                    alias,
                    instance: owner,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        InstAliasCommands::Remove { alias } => {
            let owner = ctx.registry.remove_alias(&alias)?;
            ctx.registry.save(&ctx.paths.instances_file())?;
            let resp = CoreResponse::ok(
                "inst",
                "alias.remove",
                InstAliasMutationData {
                    action: "remove".into(),
                    alias,
                    instance: owner,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        InstAliasCommands::List => {
            let mut aliases = Vec::new();
            for inst in ctx.registry.list_by_id() {
                for a in &inst.aliases {
                    aliases.push(InstAliasRow {
                        alias: a.clone(),
                        instance: inst.name.clone(),
                        id: inst.id,
                    });
                }
            }
            let resp = CoreResponse::ok("inst", "alias.list", InstAliasListData { aliases });
            ctx.emit(&resp);
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_inst_export(
    target: Option<String>,
    output: PathBuf,
    name: Option<String>,
    pack_version: String,
    summary: Option<String>,
    include_local: bool,
    include_saves: bool,
    ctx: &AppContext,
) -> Result<()> {
    let inst = ctx.resolve_target_instance(target.as_deref())?;
    let report = export_mrpack(
        &inst,
        &ctx.paths,
        ctx.config.isolate_versions,
        &MrpackExportOptions {
            output_path: output,
            name,
            pack_version,
            summary,
            include_local,
            include_saves,
        },
    )?;
    let notices = report.notices.clone();
    let resp = CoreResponse::ok("inst", "export", report).with_notices(notices);
    ctx.emit(&resp);
    Ok(())
}

// ── Inst Content Sub-Domains ─────────────────────────────────────────────────

async fn handle_inst_mod(action: ModCommands, ctx: &AppContext) -> Result<()> {
    match action {
        ModCommands::List { target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let mods_dir = game_dir.join("mods");
            let inst_dir = inst.instance_dir(&ctx.paths);
            let meta_path = inst_dir.join("mods-meta.json");
            let mods = list_installed_mods(&mods_dir, &meta_path)?;
            let pending_count = PendingModsChecklist::load(&inst_dir.join(PENDING_MODS_FILENAME))
                .map(|p| p.items.len())
                .unwrap_or(0);
            let resp = CoreResponse::ok(
                "inst",
                "mod.list",
                ModListData {
                    instance: inst.name,
                    mods,
                    pending_count,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Search {
            query,
            target,
            limit,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let downloader = ctx.downloader()?;
            let page_size = limit.clamp(1, 50);

            if ctx.json || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                let page = search_modrinth_mods_page(
                    &query,
                    &inst.minecraft_version,
                    inst.loader,
                    0,
                    page_size,
                    &downloader,
                )
                .await?;
                if ctx.json {
                    let resp = CoreResponse::ok("inst", "mod.search", &page);
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
                } else {
                    render_modrinth_page(
                        &format!(
                            "{} ({}, {}) — \"{}\"",
                            inst.name, inst.minecraft_version, inst.loader, query
                        ),
                        &page,
                        1,
                        1,
                        &ctx.theme(),
                    );
                }
                return Ok(());
            }

            paginate_modrinth_in_place(
                &format!(
                    "{} ({}, {}) — \"{}\"",
                    inst.name, inst.minecraft_version, inst.loader, query
                ),
                page_size,
                &ctx.theme(),
                |offset, lim| {
                    let dl = downloader.clone();
                    let q = query.clone();
                    let mc = inst.minecraft_version.clone();
                    let ld = inst.loader;
                    async move { search_modrinth_mods_page(&q, &mc, ld, offset, lim, &dl).await }
                },
            )
            .await
        }
        ModCommands::Add {
            mods,
            target,
            no_deps,
            download,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let mods_dir = game_dir.join("mods");
            let meta_path = inst.instance_dir(&ctx.paths).join("mods-meta.json");
            let downloader = ctx.downloader_with(download)?;
            let sink = ctx.sink(2);
            let outcome = add_mods(
                &mods,
                &inst,
                &mods_dir,
                &meta_path,
                !no_deps,
                &downloader,
                &sink,
            )
            .await?;
            let resp = CoreResponse::ok(
                "inst",
                "mod.add",
                ModAddData {
                    instance: inst.name,
                    outcome,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Update {
            name,
            target,
            check,
            download,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let mods_dir = game_dir.join("mods");
            let meta_path = inst.instance_dir(&ctx.paths).join("mods-meta.json");
            let downloader = ctx.downloader_with(download)?;
            let sink = ctx.sink(2);
            let _ = identify_untracked_mods(&mods_dir, &meta_path, &downloader).await;
            let statuses = update_mods(
                name.as_deref(),
                &inst,
                &mods_dir,
                &meta_path,
                check,
                &downloader,
                &sink,
            )
            .await?;
            let resp = CoreResponse::ok(
                "inst",
                "mod.update",
                ModUpdateData {
                    instance: inst.name,
                    check_only: check,
                    statuses,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Enable { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let entry = set_mod_enabled(
                &name,
                true,
                &game_dir.join("mods"),
                &inst.instance_dir(&ctx.paths).join("mods-meta.json"),
            )?;
            let resp = CoreResponse::ok(
                "inst",
                "mod.enable",
                ModMutationData {
                    instance: inst.name,
                    action: "enable".into(),
                    mod_entry: entry,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Disable { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let entry = set_mod_enabled(
                &name,
                false,
                &game_dir.join("mods"),
                &inst.instance_dir(&ctx.paths).join("mods-meta.json"),
            )?;
            let resp = CoreResponse::ok(
                "inst",
                "mod.disable",
                ModMutationData {
                    instance: inst.name,
                    action: "disable".into(),
                    mod_entry: entry,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Remove { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let entry = remove_mod(
                &name,
                &game_dir.join("mods"),
                &inst.instance_dir(&ctx.paths).join("mods-meta.json"),
            )?;
            let resp = CoreResponse::ok(
                "inst",
                "mod.remove",
                ModMutationData {
                    instance: inst.name,
                    action: "remove".into(),
                    mod_entry: entry,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ModCommands::Fix {
            target,
            from,
            scan_only,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let pending_path = inst.instance_dir(&ctx.paths).join(PENDING_MODS_FILENAME);
            let interactive = !scan_only
                && !ctx.json
                && !ctx.quiet
                && io::stdin().is_terminal()
                && io::stdout().is_terminal();

            if interactive {
                let pending = PendingModsChecklist::load(&pending_path)?;
                if !pending.items.is_empty() {
                    run_pending_mods_assistant(
                        &inst.name,
                        &game_dir,
                        &pending_path,
                        from,
                        &ctx.theme(),
                    )
                    .await?;
                    return Ok(());
                }
            }

            let mut checklist = PendingModsChecklist::load(&pending_path)?;
            let mut scan_dirs = Vec::new();
            if let Some(dir) = from {
                scan_dirs.push(dir);
            }
            if let Some(dl_dir) = user_downloads_dir() {
                if !scan_dirs.contains(&dl_dir) {
                    scan_dirs.push(dl_dir);
                }
            }
            let (report, remaining) = sync_pending_mods(&checklist.items, &game_dir, &scan_dirs)?;
            checklist.items = remaining;
            checklist.save_or_remove(&pending_path)?;

            let resp = CoreResponse::ok(
                "inst",
                "mod.fix",
                ModFixData {
                    instance: inst.name,
                    report,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

fn handle_inst_world(action: WorldCommands, ctx: &AppContext) -> Result<()> {
    match action {
        WorldCommands::List { target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let worlds = list_worlds(&game_dir)?;
            let resp = CoreResponse::ok(
                "inst",
                "world.list",
                WorldListData {
                    instance: inst.name,
                    worlds,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        WorldCommands::Info { world, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let info = find_world(&game_dir, &world)?;
            let resp = CoreResponse::ok(
                "inst",
                "world.info",
                WorldInfoData {
                    instance: inst.name,
                    world: info,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        WorldCommands::Export {
            world,
            target,
            output,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let inst_dir = inst.instance_dir(&ctx.paths);
            let (w, archive_path) = backup_world(&game_dir, &inst_dir, &world, output.as_deref())?;
            let archive_size_bytes = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);
            let resp = CoreResponse::ok(
                "inst",
                "world.export",
                WorldExportData {
                    instance: inst.name,
                    world: w,
                    archive_path,
                    archive_size_bytes,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        WorldCommands::Remove {
            world,
            target,
            force,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let info = find_world(&game_dir, &world)?;
            if !force && !ctx.json && io::stdin().is_terminal() {
                let prompt = if is_zh() {
                    format!(
                        "确认永久删除世界 '{}' ({})？此操作不可撤销 [y/N]: ",
                        info.folder, info.name
                    )
                } else {
                    format!(
                        "Permanently delete world '{}' ({})? [y/N]: ",
                        info.folder, info.name
                    )
                };
                if !prompt_yes_no(&prompt, false)? {
                    return Err(WmlError::Cancelled);
                }
            }
            let removed = remove_world(&game_dir, &info.folder)?;
            let resp = CoreResponse::ok(
                "inst",
                "world.remove",
                WorldRemoveData {
                    instance: inst.name,
                    world: removed,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

fn handle_inst_server(action: ServerCommands, ctx: &AppContext) -> Result<()> {
    match action {
        ServerCommands::List { target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let servers = list_servers(&game_dir)?;
            let resp = CoreResponse::ok(
                "inst",
                "server.list",
                ServerListData {
                    instance: inst.name,
                    servers,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ServerCommands::Add {
            name,
            address,
            target,
            textures,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let server = add_server(&game_dir, &name, &address, textures.to_accept_textures())?;
            let resp = CoreResponse::ok(
                "inst",
                "server.add",
                ServerMutationData {
                    instance: inst.name,
                    action: "add".into(),
                    server,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        ServerCommands::Remove { query, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let server = remove_server(&game_dir, &query)?;
            let resp = CoreResponse::ok(
                "inst",
                "server.remove",
                ServerMutationData {
                    instance: inst.name,
                    action: "remove".into(),
                    server,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

async fn handle_inst_pack(
    kind: ContentPackKind,
    action: PackCommands,
    ctx: &AppContext,
) -> Result<()> {
    let prefix = match kind {
        ContentPackKind::ResourcePack => "resourcepack",
        ContentPackKind::ShaderPack => "shader",
    };
    match action {
        PackCommands::List { target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let packs = list_content_packs(kind, &game_dir, &inst.instance_dir(&ctx.paths))?;
            let act: &'static str = if prefix == "shader" {
                "shader.list"
            } else {
                "resourcepack.list"
            };
            let resp = CoreResponse::ok(
                "inst",
                act,
                PackListData {
                    instance: inst.name,
                    kind,
                    packs,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        PackCommands::Search {
            query,
            target,
            limit,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let downloader = ctx.downloader()?;
            let page_size = limit.clamp(1, 50);
            let act: &'static str = if prefix == "shader" {
                "shader.search"
            } else {
                "resourcepack.search"
            };

            if ctx.json || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                let page = search_content_packs_page(
                    kind,
                    &query,
                    &inst.minecraft_version,
                    0,
                    page_size,
                    &downloader,
                )
                .await?;
                if ctx.json {
                    let resp = CoreResponse::ok("inst", act, &page);
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
                } else {
                    render_modrinth_page(
                        &format!("{} ({}) — \"{}\"", inst.name, inst.minecraft_version, query),
                        &page,
                        1,
                        1,
                        &ctx.theme(),
                    );
                }
                return Ok(());
            }

            paginate_modrinth_in_place(
                &format!("{} ({}) — \"{}\"", inst.name, inst.minecraft_version, query),
                page_size,
                &ctx.theme(),
                |offset, lim| {
                    let dl = downloader.clone();
                    let q = query.clone();
                    let mc = inst.minecraft_version.clone();
                    async move { search_content_packs_page(kind, &q, &mc, offset, lim, &dl).await }
                },
            )
            .await
        }
        PackCommands::Add {
            packs,
            target,
            download,
        } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let downloader = ctx.downloader_with(download)?;
            let sink = ctx.sink(2);
            let outcome = add_content_packs(
                kind,
                &packs,
                &inst.minecraft_version,
                &game_dir,
                &inst.instance_dir(&ctx.paths),
                &downloader,
                &sink,
            )
            .await?;
            let act: &'static str = if prefix == "shader" {
                "shader.add"
            } else {
                "resourcepack.add"
            };
            let resp = CoreResponse::ok(
                "inst",
                act,
                PackAddData {
                    instance: inst.name,
                    kind,
                    outcome,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        PackCommands::Enable { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let pack = set_content_pack_enabled(
                kind,
                &name,
                true,
                &game_dir,
                &inst.instance_dir(&ctx.paths),
            )?;
            let act: &'static str = if prefix == "shader" {
                "shader.enable"
            } else {
                "resourcepack.enable"
            };
            let resp = CoreResponse::ok(
                "inst",
                act,
                PackMutationData {
                    instance: inst.name,
                    action: "enable".into(),
                    pack,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        PackCommands::Disable { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let pack = set_content_pack_enabled(
                kind,
                &name,
                false,
                &game_dir,
                &inst.instance_dir(&ctx.paths),
            )?;
            let act: &'static str = if prefix == "shader" {
                "shader.disable"
            } else {
                "resourcepack.disable"
            };
            let resp = CoreResponse::ok(
                "inst",
                act,
                PackMutationData {
                    instance: inst.name,
                    action: "disable".into(),
                    pack,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        PackCommands::Remove { name, target } => {
            let inst = ctx.resolve_target_instance(target.as_deref())?;
            let game_dir = inst.game_dir(&ctx.paths, ctx.config.isolate_versions);
            let pack = remove_content_pack(
                kind,
                &name,
                &game_dir,
                &inst.instance_dir(&ctx.paths),
            )?;
            let act: &'static str = if prefix == "shader" {
                "shader.remove"
            } else {
                "resourcepack.remove"
            };
            let resp = CoreResponse::ok(
                "inst",
                act,
                PackMutationData {
                    instance: inst.name,
                    action: "remove".into(),
                    pack,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── 2. auth (a) ──────────────────────────────────────────────────────────────

async fn handle_auth(action: AuthCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        AuthCommands::Login => {
            let client_id = resolve_client_id(
                ctx.config.msa_client_id.as_deref(),
                ctx.env.msa_client_id.as_deref(),
            )?;
            let sink = ctx.sink(1);
            let account = login_microsoft_device_code(&client_id, &sink).await?;
            let outcome = ctx.accounts.save_account(&account)?;
            ctx.state.selected_account = Some(account.username.clone());
            ctx.state.save(&ctx.paths.state_file())?;

            let mut resp = CoreResponse::ok(
                "auth",
                "login",
                AuthMutationData {
                    action: "login".into(),
                    username: account.username,
                    uuid: Some(account.uuid),
                    storage: Some(outcome.backend),
                },
            );
            if let Some(notice) = outcome.first_fallback_notice {
                resp = resp.with_notice(notice);
            }
            ctx.emit(&resp);
            Ok(())
        }
        AuthCommands::Logout { account } => {
            let target = account
                .or_else(|| ctx.state.selected_account.clone())
                .ok_or(WmlError::AuthenticationRequired)?;
            let removed = ctx
                .accounts
                .remove_account(&target)?
                .ok_or_else(|| WmlError::Account(format!("Account '{target}' not found")))?;
            if ctx.state.selected_account.as_deref() == Some(removed.username.as_str()) {
                let remaining = ctx.accounts.list_summaries()?;
                ctx.state.selected_account = remaining.first().map(|a| a.username.clone());
                ctx.state.save(&ctx.paths.state_file())?;
            }
            let resp = CoreResponse::ok(
                "auth",
                "logout",
                AuthMutationData {
                    action: "logout".into(),
                    username: removed.username,
                    uuid: Some(removed.uuid),
                    storage: Some(removed.storage),
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        AuthCommands::List => {
            let summaries = ctx.accounts.list_summaries()?;
            let selected = ctx.state.selected_account.clone();
            let accounts = summaries
                .iter()
                .map(|s| AuthAccountRow::from_summary(s, selected.as_deref()))
                .collect();
            let resp = CoreResponse::ok("auth", "list", AuthListData { selected, accounts });
            ctx.emit(&resp);
            Ok(())
        }
        AuthCommands::Info { account } => {
            let summaries = ctx.accounts.list_summaries()?;
            let selected = ctx.state.selected_account.as_deref();
            let summary = match account.as_deref() {
                Some(q) => summaries
                    .iter()
                    .find(|a| a.username.eq_ignore_ascii_case(q) || a.uuid == q)
                    .ok_or_else(|| WmlError::Account(format!("Account '{q}' not found")))?,
                None => selected
                    .and_then(|sel| summaries.iter().find(|a| a.username == sel))
                    .or_else(|| summaries.first())
                    .ok_or(WmlError::AuthenticationRequired)?,
            };
            let resp = CoreResponse::ok(
                "auth",
                "info",
                AuthInfoData {
                    account: AuthAccountRow::from_summary(summary, selected),
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        AuthCommands::Use { account } => {
            let summaries = ctx.accounts.list_summaries()?;
            let found = summaries
                .iter()
                .find(|a| a.username.eq_ignore_ascii_case(&account) || a.uuid == account)
                .ok_or_else(|| WmlError::Account(format!("Account '{account}' not found")))?;
            ctx.state.selected_account = Some(found.username.clone());
            ctx.state.save(&ctx.paths.state_file())?;
            let resp = CoreResponse::ok(
                "auth",
                "use",
                AuthMutationData {
                    action: "use".into(),
                    username: found.username.clone(),
                    uuid: Some(found.uuid.clone()),
                    storage: Some(found.storage),
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        AuthCommands::Update { account } => {
            let acc = match account.as_deref() {
                Some(q) => ctx.accounts.load_account(q)?,
                None => ctx
                    .accounts
                    .active_account(ctx.state.selected_account.as_deref())?,
            };
            let client_id = resolve_client_id(
                ctx.config.msa_client_id.as_deref(),
                ctx.env.msa_client_id.as_deref(),
            )?;
            let refreshed = refresh_microsoft_account(&client_id, &acc.refresh_token).await?;
            let outcome = ctx.accounts.save_account(&refreshed)?;
            let mut resp = CoreResponse::ok(
                "auth",
                "update",
                AuthMutationData {
                    action: "update".into(),
                    username: refreshed.username,
                    uuid: Some(refreshed.uuid),
                    storage: Some(outcome.backend),
                },
            );
            if let Some(notice) = outcome.first_fallback_notice {
                resp = resp.with_notice(notice);
            }
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── 3. cfg (c) ───────────────────────────────────────────────────────────────

async fn handle_cfg(action: CfgCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        CfgCommands::Init { force } => {
            run_init_wizard(ctx, force).await?;
            let resp = CoreResponse::ok(
                "cfg",
                "init",
                CfgInitData {
                    config_file: ctx.paths.config_file(),
                    language: ctx.config.language.to_string(),
                    isolate_versions: ctx.config.isolate_versions,
                    java_selection: ctx.config.java.selection.clone(),
                    java_auto_download: ctx.config.java.auto_download,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        CfgCommands::List => {
            let resp = CoreResponse::ok(
                "cfg",
                "list",
                CfgListData {
                    config_file: ctx.paths.config_file(),
                    config: ctx.config.clone(),
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        CfgCommands::Info { key } => {
            let value = ctx.config.get_key(&key)?;
            let resp = CoreResponse::ok("cfg", "info", CfgKeyData { key, value });
            ctx.emit(&resp);
            Ok(())
        }
        CfgCommands::Set { key, value } => {
            let updated = Config::update_key_in_file(
                &ctx.paths.config_file(),
                &key,
                &value,
                ctx.comment_locale(),
            )?;
            let shown = updated.get_key(&key)?;
            ctx.config = updated;
            let resp = CoreResponse::ok("cfg", "set", CfgKeyData { key, value: shown });
            ctx.emit(&resp);
            Ok(())
        }
        CfgCommands::Remove { yes } => {
            if !yes && !ctx.json && io::stdin().is_terminal() {
                let prompt = if is_zh() {
                    "确认将 config.toml 重置为默认配置？[y/N]: "
                } else {
                    "Reset config.toml to built-in defaults? [y/N]: "
                };
                if !prompt_yes_no(prompt, false)? {
                    return Err(WmlError::Cancelled);
                }
            }
            let defaults = Config::default();
            let path = ctx.paths.config_file();
            defaults.save_with_comments(&path, ctx.comment_locale())?;
            ctx.config = defaults;
            let resp = CoreResponse::ok(
                "cfg",
                "remove",
                CfgResetData {
                    config_file: path,
                    reset: true,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        CfgCommands::Path => {
            let p = &ctx.paths;
            let resp = CoreResponse::ok(
                "cfg",
                "path",
                CfgPathsData {
                    config_dir: p.config_dir.clone(),
                    config_file: p.config_file(),
                    data_dir: p.data_dir.clone(),
                    state_file: p.state_file(),
                    instances_file: p.instances_file(),
                    versions_dir: p.versions_dir(),
                    libraries_dir: p.libraries_dir(),
                    assets_dir: p.assets_dir(),
                    runtimes_dir: p.runtimes_dir(),
                    cache_dir: p.cache_dir.clone(),
                    logs_dir: p.logs_dir.clone(),
                    secrets_dir: p.secrets_dir.clone(),
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── 4. java (j) ──────────────────────────────────────────────────────────────

async fn handle_java(action: JavaCommands, ctx: &mut AppContext) -> Result<()> {
    match action {
        JavaCommands::List => {
            let runtimes = discover_all_javas(&ctx.paths);
            let resp = CoreResponse::ok(
                "java",
                "list",
                JavaListData {
                    default_selection: ctx.config.java.selection.clone(),
                    auto_download: ctx.config.java.auto_download,
                    runtimes,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        JavaCommands::Add { spec, download } => {
            let downloader = ctx.downloader_with(download)?;
            let sink = ctx.sink(3);
            let (record, _) =
                install_official_java_runtime(&spec, &ctx.paths, &downloader, &sink).await?;
            let resp = CoreResponse::ok("java", "add", JavaAddData { record });
            ctx.emit(&resp);
            Ok(())
        }
        JavaCommands::Use { spec } => {
            let updated = Config::update_key_in_file(
                &ctx.paths.config_file(),
                "java.selection",
                &spec,
                ctx.comment_locale(),
            )?;
            let selection = updated.java.selection.clone();
            ctx.config = updated;
            let resp = CoreResponse::ok("java", "use", JavaUseData { selection });
            ctx.emit(&resp);
            Ok(())
        }
        JavaCommands::Remove { spec } => {
            let (component, removed_path) = remove_managed_runtime(&ctx.paths, &spec)?;
            let resp = CoreResponse::ok(
                "java",
                "remove",
                JavaRemoveData {
                    component,
                    removed_path,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── 5. log (lg) ──────────────────────────────────────────────────────────────

fn handle_log(action: LogCommands, ctx: &AppContext) -> Result<()> {
    match action {
        LogCommands::List { limit } => {
            let entries = list_logs(&ctx.paths.logs_dir, limit)?;
            let resp = CoreResponse::ok(
                "log",
                "list",
                LogListData {
                    logs_dir: ctx.paths.logs_dir.clone(),
                    entries,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        LogCommands::Export { output, instance } => {
            let inst = match instance.as_deref() {
                Some(t) => Some(ctx.resolve_target_instance(Some(t))?),
                None => None,
            };
            let game_dir = inst
                .as_ref()
                .map(|i| i.game_dir(&ctx.paths, ctx.config.isolate_versions));
            let bundle_path = create_error_bundle(
                &ctx.paths.logs_dir,
                output.as_deref(),
                &BundleInput {
                    instance_name: inst.as_ref().map(|i| i.name.clone()),
                    minecraft_version: inst.as_ref().map(|i| i.minecraft_version.clone()),
                    loader: inst.as_ref().map(|i| i.loader.to_string()),
                    launcher_log: Some(ctx.log_session.session_log_path.clone()),
                    game_dir,
                    ..Default::default()
                },
            )?;
            let size_bytes = fs::metadata(&bundle_path).map(|m| m.len()).unwrap_or(0);
            let resp = CoreResponse::ok(
                "log",
                "export",
                LogExportData {
                    bundle_path,
                    size_bytes,
                },
            );
            ctx.emit(&resp);
            Ok(())
        }
        LogCommands::Clean { keep } => {
            let report = clean_old_logs(&ctx.paths.logs_dir, keep)?;
            let resp = CoreResponse::ok("log", "clean", LogCleanData { report });
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── 6. tools (t) ─────────────────────────────────────────────────────────────

fn handle_tools(action: ToolsCommands, ctx: &AppContext) -> Result<()> {
    match action {
        ToolsCommands::Banner => {
            let info = build_banner();
            let resp = CoreResponse::ok("tools", "banner", info);
            ctx.emit(&resp);
            Ok(())
        }
        ToolsCommands::Doctor => {
            let report = run_doctor(
                &ctx.paths,
                &ctx.config,
                &ctx.state,
                &ctx.accounts,
                &ctx.registry,
                ctx.env.msa_client_id.as_deref(),
            );
            let resp = CoreResponse::ok("tools", "doctor", report);
            ctx.emit(&resp);
            Ok(())
        }
    }
}

// ── Guided Pending Mods Completion Assistant ─────────────────────────────────

async fn run_pending_mods_assistant(
    instance_name: &str,
    game_dir: &Path,
    pending_path: &Path,
    extra_scan_dir: Option<PathBuf>,
    theme: &Theme,
) -> Result<()> {
    let mut checklist = PendingModsChecklist::load(pending_path)?;
    if checklist.items.is_empty() {
        return Ok(());
    }

    // Keep the initial list so completed rows turn green in place instead of disappearing abruptly.
    let session_items = checklist.items.clone();
    let mut scan_dirs: Vec<PathBuf> = Vec::new();
    if let Some(extra) = extra_scan_dir {
        scan_dirs.push(extra);
    }
    if let Some(dl_dir) = user_downloads_dir() {
        if !scan_dirs.contains(&dl_dir) {
            scan_dirs.push(dl_dir);
        }
    }

    let zh = is_zh();
    let mut notice_line: Option<String> = None;

    loop {
        let (report, remaining) = sync_pending_mods(&session_items, game_dir, &scan_dirs)?;
        checklist.items = remaining;
        checklist.save_or_remove(pending_path)?;

        clear_screen_in_place();
        render_pending_mods_table(instance_name, &report, theme);

        if let Some(msg) = notice_line.take() {
            println!("\n  {msg}");
        }

        if report.remaining == 0 {
            println!(
                "\n{} {}",
                theme.bold_green("✓"),
                if zh {
                    format!("全部 {} 个待补充 Mod 已校验并归位完成！", report.total)
                } else {
                    format!("All {} pending mod(s) verified and imported!", report.total)
                }
            );
            return Ok(());
        }

        println!();
        if zh {
            println!(
                "  {}",
                theme.dim("操作: [o] 浏览器打开待下项(每次最多5个) | [o 编号] 打开指定项 | [s] 扫描下载目录(或 s <路径>)")
            );
            println!(
                "  {}",
                theme.dim("      [w] 自动监听下载目录并归位(推荐) | [l] 显示链接 | [q] 稍后继续 (wml i m fx)")
            );
        } else {
            println!(
                "  {}",
                theme.dim("Actions: [o] open missing in browser (up to 5) | [o #] open item | [s] scan Downloads (or s <path>)")
            );
            println!(
                "  {}",
                theme.dim("         [w] auto-watch Downloads (recommended) | [l] show URLs | [q] save & resume later (wml i m fx)")
            );
        }

        let input = prompt_line(if zh { "\n请选择操作 [o/s/w/l/q]: " } else { "\nChoose action [o/s/w/l/q]: " })?;
        let trimmed = input.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower == "q" || lower == "quit" || lower == "exit" {
            return Ok(());
        } else if lower.is_empty() || lower == "s" || lower == "scan" {
            let (r2, rem2) = sync_pending_mods(&session_items, game_dir, &scan_dirs)?;
            checklist.items = rem2;
            checklist.save_or_remove(pending_path)?;
            notice_line = Some(if r2.newly_imported > 0 {
                theme.bold_green(&if zh {
                    format!("本次扫描自动归位 {} 个文件！", r2.newly_imported)
                } else {
                    format!("Imported {} new file(s)!", r2.newly_imported)
                })
            } else {
                theme.dim(if zh {
                    "暂未在下载目录发现新的匹配文件（浏览器尚未下载完成的文件会被自动跳过）。"
                } else {
                    "No new matching completed downloads found yet."
                })
            });
        } else if let Some(path_arg) = trimmed
            .strip_prefix("s ")
            .or_else(|| trimmed.strip_prefix("S "))
            .or_else(|| trimmed.strip_prefix("scan "))
        {
            let custom = PathBuf::from(path_arg.trim().trim_matches('"'));
            if custom.is_dir() {
                if !scan_dirs.contains(&custom) {
                    scan_dirs.insert(0, custom.clone());
                }
                notice_line = Some(theme.cyan(&if zh {
                    format!("已添加并扫描目录: {}", custom.display())
                } else {
                    format!("Added & scanning folder: {}", custom.display())
                }));
            } else {
                notice_line = Some(theme.bold_yellow(&if zh {
                    format!("目录不存在: {}", custom.display())
                } else {
                    format!("Directory not found: {}", custom.display())
                }));
            }
        } else if lower == "o" || lower == "open" || lower.starts_with("o ") || lower.starts_with("open ") {
            let arg = trimmed
                .split_once(' ')
                .map(|(_, rest)| rest.trim())
                .unwrap_or("");
            let indices = select_pending_indices(&report, arg);
            if indices.is_empty() {
                notice_line = Some(theme.bold_yellow(if zh {
                    "未找到对应的待下载编号（示例: `o`、`o 2` 或 `o 1-5`）。"
                } else {
                    "No matching pending item index (examples: `o`, `o 2`, or `o 1-5`)."
                }));
            } else {
                let mut opened = 0usize;
                for &idx in &indices {
                    if let Some(st) = report.statuses.get(idx) {
                        if open_url_in_browser(&st.item.download_page_url).is_ok() {
                            opened += 1;
                        }
                    }
                }
                notice_line = Some(theme.cyan(&if zh {
                    format!("已在浏览器打开 {opened} 个官方下载页面，下载完成后输入 `s` 扫描或 `w` 自动监听归位。")
                } else {
                    format!("Opened {opened} official download page(s) in browser; press `s` to scan or `w` to auto-watch.")
                }));
            }
        } else if lower == "w" || lower == "watch" {
            let done = watch_pending_mods_until_done(
                instance_name,
                &session_items,
                game_dir,
                pending_path,
                &scan_dirs,
                theme,
            )
            .await?;
            if done {
                return Ok(());
            }
            notice_line = Some(theme.dim(if zh {
                "已退出自动监听模式，你可以继续执行其它操作。"
            } else {
                "Exited watch mode."
            }));
        } else if lower == "l" || lower == "links" {
            println!();
            for (idx, st) in report.statuses.iter().enumerate() {
                if !st.installed {
                    println!(
                        "  {} {}  {}",
                        theme.bold_yellow(&format!("[{}]", idx + 1)),
                        theme.bold(&st.item.name),
                        theme.cyan(&st.item.download_page_url)
                    );
                }
            }
            let _ = prompt_line(if zh { "\n按回车返回清单..." } else { "\nPress Enter to return..." });
        }
    }
}

async fn watch_pending_mods_until_done(
    instance_name: &str,
    session_items: &[wml_core::inst::ManualCurseForgeMod],
    game_dir: &Path,
    pending_path: &Path,
    scan_dirs: &[PathBuf],
    theme: &Theme,
) -> Result<bool> {
    let zh = is_zh();
    let mut last_satisfied = usize::MAX;
    let mut checklist = PendingModsChecklist::load(pending_path)?;

    loop {
        let (report, remaining) = sync_pending_mods(session_items, game_dir, scan_dirs)?;
        checklist.items = remaining;
        checklist.save_or_remove(pending_path)?;

        if report.satisfied != last_satisfied {
            last_satisfied = report.satisfied;
            clear_screen_in_place();
            render_pending_mods_table(instance_name, &report, theme);
            if report.remaining == 0 {
                println!(
                    "\n{} {}",
                    theme.bold_green("✓"),
                    if zh {
                        format!("全部 {} 个待补充 Mod 已自动校验并归位完成！", report.total)
                    } else {
                        format!("All {} pending mod(s) auto-imported and verified!", report.total)
                    }
                );
                return Ok(true);
            }
            println!(
                "\n  {} {}",
                theme.bold_cyan("●"),
                if zh {
                    "自动监听中：在浏览器完成下载后将自动校验并归位（按 Ctrl+C 返回菜单）..."
                } else {
                    "Watching Downloads: completed files will auto-import in place (press Ctrl+C to return)..."
                }
            );
        }

        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(1200)) => {}
            _ = tokio::signal::ctrl_c() => {
                return Ok(false);
            }
        }
    }
}

fn select_pending_indices(report: &wml_core::inst::PendingModsReport, arg: &str) -> Vec<usize> {
    if arg.is_empty() {
        return report
            .statuses
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.installed)
            .map(|(i, _)| i)
            .take(5)
            .collect();
    }
    if let Some((a, b)) = arg.split_once('-') {
        if let (Ok(start), Ok(end)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
            let lo = start.max(1);
            let hi = end.min(report.statuses.len());
            if lo <= hi {
                return (lo - 1..hi).collect();
            }
        }
    }
    let mut out = Vec::new();
    for tok in arg.split(|c: char| c.is_whitespace() || c == ',') {
        if let Ok(n) = tok.parse::<usize>() {
            if n >= 1 && n <= report.statuses.len() {
                out.push(n - 1);
            }
        }
    }
    out
}

fn open_url_in_browser(url: &str) -> io::Result<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to open non-HTTP(S) URL",
        ));
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(())
    }
}

// ── In-place cached pagination & parsing helpers ─────────────────────────────

fn render_modrinth_page(
    header: &str,
    page: &ModSearchPage,
    page_num: usize,
    total_pages: usize,
    theme: &Theme,
) {
    let zh = is_zh();
    println!(
        "{}  {}",
        theme.section(header),
        theme.dim(&format!(
            "{} {page_num}/{total_pages} · {} {}",
            if zh { "第" } else { "Page" },
            page.total_hits,
            if zh { "项" } else { "hits" }
        ))
    );
    if page.hits.is_empty() {
        println!(
            "  {}",
            theme.dim(tr("No matching Modrinth projects found.", "未找到匹配的 Modrinth 项目。"))
        );
        return;
    }
    println!(
        "{}",
        theme.bold(&format!(
            "  {}  {}  {}  {}",
            pad_display_width("SLUG", 24),
            pad_display_width(if zh { "名称" } else { "TITLE" }, 24),
            pad_display_width(if zh { "下载量" } else { "DL" }, 8),
            if zh { "简介" } else { "DESCRIPTION" }
        ))
    );
    println!("  {}", theme.rule(92));
    for h in &page.hits {
        println!(
            "  {}  {}  {}  {}",
            theme.cyan(&pad_display_width(&clean_and_truncate_display(&h.slug, 24), 24)),
            theme.bold(&pad_display_width(&clean_and_truncate_display(&h.title, 24), 24)),
            theme.green(&pad_display_width(&format_compact_downloads(h.downloads), 8)),
            theme.dim(&clean_and_truncate_display(&h.description, 34))
        );
    }
}

async fn paginate_modrinth_in_place<F, Fut>(
    header: &str,
    page_size: usize,
    theme: &Theme,
    fetch_page: F,
) -> Result<()>
where
    F: Fn(usize, usize) -> Fut,
    Fut: std::future::Future<Output = Result<ModSearchPage>>,
{
    let mut cache: HashMap<usize, ModSearchPage> = HashMap::new();
    let mut current_page = 1usize;

    loop {
        if !cache.contains_key(&current_page) {
            let offset = (current_page - 1) * page_size;
            let page = fetch_page(offset, page_size).await?;
            cache.insert(current_page, page);
        }
        let page = &cache[&current_page];
        let total_pages = page.total_hits.max(1).div_ceil(page_size).max(1);

        clear_screen_in_place();
        render_modrinth_page(header, page, current_page, total_pages, theme);
        if total_pages <= 1 {
            return Ok(());
        }

        let prompt = if is_zh() {
            format!("\n[n 下一页 | p 上一页 | 页码 1-{total_pages} | q 退出]: ")
        } else {
            format!("\n[n next | p prev | page 1-{total_pages} | q quit]: ")
        };
        let input = prompt_line(&prompt)?;
        let cmd = input.trim().to_ascii_lowercase();
        if cmd == "q" || cmd == "quit" || cmd == "exit" {
            return Ok(());
        } else if cmd == "n" || cmd == "next" || cmd.is_empty() {
            if current_page < total_pages {
                current_page += 1;
            }
        } else if cmd == "p" || cmd == "prev" {
            if current_page > 1 {
                current_page -= 1;
            }
        } else if let Ok(p) = cmd.parse::<usize>() {
            if p >= 1 && p <= total_pages {
                current_page = p;
            }
        }
    }
}

fn paginate_local_rows(
    header: &str,
    cols: (&str, &str, &str),
    rows: &[(String, String, String)],
    page_size: usize,
    theme: &Theme,
) -> Result<()> {
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let total_pages = rows.len().max(1).div_ceil(page_size).max(1);
    let mut current_page = 1usize;
    let zh = is_zh();

    loop {
        if interactive && total_pages > 1 {
            clear_screen_in_place();
        }
        println!(
            "{}  {}",
            theme.section(header),
            theme.dim(&format!(
                "{} {current_page}/{total_pages} · {} {}",
                if zh { "第" } else { "Page" },
                rows.len(),
                if zh { "项" } else { "items" }
            ))
        );
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}",
                pad_display_width(cols.0, 26),
                pad_display_width(cols.1, 14),
                cols.2
            ))
        );
        println!("  {}", theme.rule(60));
        let start = (current_page - 1) * page_size;
        let end = (start + page_size).min(rows.len());
        for (a, b, c) in &rows[start..end] {
            println!(
                "  {}  {}  {}",
                theme.cyan(&pad_display_width(a, 26)),
                pad_display_width(b, 14),
                theme.dim(c)
            );
        }

        if !interactive || total_pages <= 1 {
            return Ok(());
        }
        let prompt = if zh {
            format!("\n[n 下一页 | p 上一页 | 页码 1-{total_pages} | q 退出]: ")
        } else {
            format!("\n[n next | p prev | page 1-{total_pages} | q quit]: ")
        };
        let input = prompt_line(&prompt)?;
        let cmd = input.trim().to_ascii_lowercase();
        if cmd == "q" || cmd == "quit" || cmd == "exit" {
            return Ok(());
        } else if cmd == "n" || cmd == "next" || cmd.is_empty() {
            if current_page < total_pages {
                current_page += 1;
            }
        } else if cmd == "p" || cmd == "prev" {
            if current_page > 1 {
                current_page -= 1;
            }
        } else if let Ok(p) = cmd.parse::<usize>() {
            if p >= 1 && p <= total_pages {
                current_page = p;
            }
        }
    }
}

fn parse_nullable_str(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("clear") {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_inheritable_u32(key: &str, raw: &str) -> Result<Option<u32>> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let val: u32 = t
        .parse()
        .map_err(|_| WmlError::Config(format!("{key} must be an integer or 'inherit', got '{t}'")))?;
    Ok(Some(val))
}

fn parse_inheritable_bool(key: &str, raw: &str) -> Result<Option<bool>> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "inherit" | "none" => Ok(None),
        "true" | "1" | "yes" | "on" => Ok(Some(true)),
        "false" | "0" | "no" | "off" => Ok(Some(false)),
        other => Err(WmlError::Config(format!(
            "{key} must be true/false/inherit, got '{other}'"
        ))),
    }
}

fn parse_inheritable_args(raw: &str) -> Option<Vec<String>> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.split_whitespace().map(str::to_string).collect())
    }
}
