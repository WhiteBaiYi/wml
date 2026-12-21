use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::oneshot;

use wml_core::auth::{
    fetch_public_skin_profile_by_uuid, fetch_skin_profile, fetch_texture_data_url,
    hide_active_cape, import_wardrobe_skin, list_wardrobe_skins, login_microsoft_device_code,
    refresh_microsoft_account, remove_wardrobe_skin, reset_skin, resolve_client_id,
    set_active_cape, upload_skin_file, wardrobe_skin_data_url, AccountSummary,
    MinecraftSkinProfile, SkinVariant, WardrobeSkinEntry,
};
use wml_core::cfg::{
    Config, InstanceConfig, InstanceConfigPatch, LaunchCliOverrides, LaunchConfig,
    NativeLibsPatch, QuickPlayPatch,
};
use wml_core::error::WmlError;
use wml_core::inst::{
    add_content_packs, add_mods, add_server, backup_world, build_launch_plan, check_loader_upgrade,
    ensure_version_files, export_mrpack, force_kill_process_tree, inspect_modpack,
    install_instance, install_modpack, list_content_packs, list_installed_mods,
    list_loader_versions, list_servers, list_worlds, remove_content_pack, remove_mod,
    remove_server, remove_world, run_minecraft_with_stop_and_pid, search_content_packs_page,
    search_modrinth_mods_page, set_content_pack_enabled, set_mod_enabled,
    summarize_instance_content, sync_pending_mods, update_mods, upgrade_instance_loader,
    user_downloads_dir, BuildLaunchOptions, ContentPackEntry, ContentPackKind, InstallRequest,
    InstallState, Instance, InstanceContentCounts, LoaderKind, LoaderUpgradeCheck,
    LoaderUpgradeOutcome, ManualCurseForgeMod, ModSearchPage, ModpackInspection,
    ModpackInstallOptions, MrpackExportOptions, MrpackExportReport, NativeLibMode,
    NativeLibOverride, PendingModsChecklist, PendingModsReport, RunOptions, ServerEntry,
    VersionFilter, VersionManifest, VersionMetadata, WorldInfo, PENDING_MODS_FILENAME,
};
use wml_core::java::{
    discover_all_javas, install_official_java_runtime, lookup_local_or_managed_java,
    remove_managed_runtime, resolve_java_smart, DiscoveredJava, JavaResolveRequest,
    LocalJavaLookup, ManagedRuntimeRecord,
};
use wml_core::log::bundle::{create_error_bundle, BundleInput};
use wml_core::log::{clean_old_logs, list_logs, LogCleanReport, LogEntry};
use wml_core::protocol::{CoreError, CoreResponse};
use wml_core::tools::{run_doctor, DoctorReport};

use crate::state::{
    to_core_err, GameLifecycleEvent, GuiState, RunningGameHandle, RunningGameSnapshot,
    TauriEventSink,
};

type CmdResult<T> = std::result::Result<CoreResponse<T>, CoreError>;

async fn run_cancellable<T, F>(state: &GuiState, fut: F) -> std::result::Result<T, CoreError>
where
    T: Send + 'static,
    F: std::future::Future<Output = wml_core::error::Result<T>> + Send + 'static,
{
    let handle = tokio::spawn(fut);
    let abort_handle = handle.abort_handle();
    if let Ok(mut slot) = state.active_download_task.lock() {
        *slot = Some(abort_handle);
    }
    let res = handle.await;
    if let Ok(mut slot) = state.active_download_task.lock() {
        *slot = None;
    }
    match res {
        Ok(inner) => inner.map_err(to_core_err),
        Err(join_err) if join_err.is_cancelled() => Err(to_core_err(WmlError::Launch(
            "Task cancelled by user".into(),
        ))),
        Err(join_err) => Err(to_core_err(WmlError::Launch(format!(
            "Background task failed: {join_err}"
        )))),
    }
}

#[tauri::command]
pub async fn task_cancel(app: AppHandle, state: State<'_, GuiState>) -> CmdResult<bool> {
    let aborted = if let Ok(mut slot) = state.active_download_task.lock() {
        if let Some(handle) = slot.take() {
            handle.abort();
            true
        } else {
            false
        }
    } else {
        false
    };
    if aborted {
        let _ = app.emit("wml://task-cancelled", ());
    }
    Ok(CoreResponse::ok("tools", "cancel", aborted))
}

// ── DTOs returned inside CoreResponse<T> ─────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct PathsInfo {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub versions_dir: PathBuf,
    pub libraries_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub runtimes_dir: PathBuf,
    pub skins_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub secrets_dir: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct BootstrapData {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub config: Config,
    pub paths: PathsInfo,
    pub selected_instance: Option<String>,
    pub instances: Vec<Instance>,
    pub selected_account: Option<String>,
    pub accounts: Vec<AccountSummary>,
    pub running_game: RunningGameSnapshot,
}

#[derive(Debug, Serialize)]
pub struct InstanceDetailData {
    pub instance: Instance,
    pub selected: bool,
    pub instance_dir: PathBuf,
    pub game_dir: PathBuf,
    pub effective_java: String,
    pub effective_max_memory_mb: u32,
    pub effective_min_memory_mb: u32,
    pub effective_isolated: bool,
    pub instance_config: InstanceConfig,
    pub content: InstanceContentCounts,
    pub pending_mods: usize,
    pub detected_system_lwjgl: Option<PathBuf>,
    pub detected_system_openal: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
pub struct InstAddPayload {
    pub source: String,
    pub name: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub isolated: Option<bool>,
    pub java: Option<String>,
    pub select_after: Option<bool>,
    pub force: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct InstAddResult {
    pub instance: Instance,
    pub warnings: Vec<String>,
    pub pending_mods: Vec<ManualCurseForgeMod>,
}

#[derive(Debug, Deserialize)]
pub struct InstSetPayload {
    pub java_selection: Option<String>,
    pub java_auto_download: Option<String>,
    pub max_memory_mb: Option<String>,
    pub min_memory_mb: Option<String>,
    pub extra_jvm_args: Option<String>,
    pub isolated: Option<bool>,
    pub game_dir: Option<String>,
    pub window_width: Option<String>,
    pub window_height: Option<String>,
    pub fullscreen: Option<String>,
    pub fullscreen_width: Option<String>,
    pub fullscreen_height: Option<String>,
    pub graphics_backend: Option<String>,
    pub vulkan_validation: Option<bool>,
    pub render_debug_labels: Option<bool>,
    pub demo: Option<bool>,
    pub disable_multiplayer: Option<bool>,
    pub disable_chat: Option<bool>,
    pub jfr_profile: Option<bool>,
    pub proxy_host: Option<String>,
    pub proxy_port: Option<String>,
    pub extra_game_args: Option<String>,
    pub lwjgl: Option<String>,
    pub openal: Option<String>,
    pub qp_world: Option<String>,
    pub qp_server: Option<String>,
    pub qp_realms: Option<String>,
    pub qp_log: Option<String>,
    pub clear_qp: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct VersionCatalogItem {
    pub id: String,
    pub kind: String,
    pub release_time: String,
}

#[derive(Debug, Serialize)]
pub struct ModListPayload {
    pub instance: String,
    pub mods: Vec<wml_core::inst::InstalledMod>,
    pub pending_mods: Vec<ManualCurseForgeMod>,
}

#[derive(Debug, Serialize)]
pub struct SkinProfileData {
    pub profile: MinecraftSkinProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_skin_data_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WardrobeSkinItem {
    #[serde(flatten)]
    pub entry: WardrobeSkinEntry,
    pub data_url: String,
}

#[derive(Debug, Serialize)]
pub struct JavaListPayload {
    pub default_selection: String,
    pub auto_download: bool,
    pub runtimes: Vec<DiscoveredJava>,
}

// ── Bootstrap & Config ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn app_bootstrap(state: State<'_, GuiState>) -> CmdResult<BootstrapData> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let registry = state.load_registry(&paths).map_err(to_core_err)?;
    let accounts = state.accounts.list_summaries().map_err(to_core_err)?;
    let running_game = state.running_snapshot().await;

    let instances: Vec<Instance> = registry.list_by_id().into_iter().cloned().collect();
    Ok(CoreResponse::ok(
        "cfg",
        "bootstrap",
        BootstrapData {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            config,
            paths: build_paths_info(&paths),
            selected_instance: launcher_state.selected_instance,
            instances,
            selected_account: launcher_state.selected_account,
            accounts,
            running_game,
        },
    ))
}

#[tauri::command]
pub async fn cfg_set(
    key: String,
    value: String,
    state: State<'_, GuiState>,
) -> CmdResult<Config> {
    let _guard = state.write_lock.lock().await;
    let (cfg, _, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let updated = Config::update_key_in_file(
        &state.base_paths.config_file(),
        &key,
        &value,
        state.comment_locale(&cfg),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("cfg", "set", updated))
}

fn resolve_effective_game_dir(
    inst: &Instance,
    paths: &wml_core::cfg::StoragePaths,
    config: &Config,
) -> PathBuf {
    let inst_cfg = InstanceConfig::load_if_exists(&inst.instance_config_path(paths))
        .ok()
        .flatten();
    if let Some(custom) = inst_cfg.as_ref().and_then(|c| c.game_dir.clone()) {
        if !custom.as_os_str().is_empty() {
            return custom;
        }
    }
    let inst_iso = inst_cfg
        .as_ref()
        .and_then(|c| c.isolated)
        .unwrap_or(inst.isolated);
    inst.game_dir(paths, inst_iso && config.isolate_versions)
}

#[tauri::command]
pub async fn open_path_in_os(path: String, create_if_missing: Option<bool>) -> CmdResult<bool> {
    let target = path.trim();
    if target.is_empty() {
        return Err(to_core_err(WmlError::Config("Path cannot be empty".into())));
    }
    if create_if_missing.unwrap_or(false)
        && !target.starts_with("http://")
        && !target.starts_with("https://")
    {
        let p = Path::new(target);
        if !p.exists() {
            fs::create_dir_all(p).map_err(|e| to_core_err(WmlError::io_path(p, e)))?;
        }
    }
    spawn_os_open(target).map_err(|e| to_core_err(WmlError::Io(e)))?;
    Ok(CoreResponse::ok("tools", "open_path", true))
}

// ── Instances Lifecycle ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn inst_list(state: State<'_, GuiState>) -> CmdResult<Vec<Instance>> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    Ok(CoreResponse::ok(
        "inst",
        "list",
        reg.list_by_id().into_iter().cloned().collect(),
    ))
}

#[tauri::command]
pub async fn inst_info(
    target: String,
    state: State<'_, GuiState>,
) -> CmdResult<InstanceDetailData> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let inst_dir = inst.instance_dir(&paths);
    let inst_cfg = InstanceConfig::load_if_exists(&inst.instance_config_path(&paths))
        .map_err(to_core_err)?
        .unwrap_or_else(|| InstanceConfig::from_global_template(&config, None, inst.isolated));
    let ovr = inst_cfg.to_overrides();
    let launch_cfg = LaunchConfig::resolve(
        &LaunchCliOverrides::default(),
        &state.env,
        &inst,
        Some(&ovr),
        &config,
    );
    let game_dir = launch_cfg.game_dir.clone().unwrap_or_else(|| {
        if launch_cfg.isolate {
            inst_dir.clone()
        } else {
            paths.data_dir.clone()
        }
    });
    let content = summarize_instance_content(&game_dir, &inst_dir);
    let pending_mods = PendingModsChecklist::load(&inst_dir.join(PENDING_MODS_FILENAME))
        .map(|p| p.items.len())
        .unwrap_or(0);

    Ok(CoreResponse::ok(
        "inst",
        "info",
        InstanceDetailData {
            selected: launcher_state.selected_instance.as_deref() == Some(inst.name.as_str()),
            instance: inst,
            instance_dir: inst_dir,
            game_dir,
            effective_java: launch_cfg.java_preference.to_string(),
            effective_max_memory_mb: launch_cfg.max_memory_mb,
            effective_min_memory_mb: launch_cfg.min_memory_mb,
            effective_isolated: launch_cfg.isolate,
            instance_config: inst_cfg,
            content,
            pending_mods,
            detected_system_lwjgl: wml_core::launch::detect_system_lwjgl(),
            detected_system_openal: wml_core::launch::detect_system_openal(),
        },
    ))
}

#[tauri::command]
pub async fn inst_use(target: String, state: State<'_, GuiState>) -> CmdResult<Instance> {
    let _guard = state.write_lock.lock().await;
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    launcher_state.selected_instance = Some(inst.name.clone());
    launcher_state.save(&paths.state_file()).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "use", inst))
}

#[tauri::command]
pub async fn inst_inspect_modpack(
    archive_path: String,
    state: State<'_, GuiState>,
) -> CmdResult<ModpackInspection> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let info = inspect_modpack(Path::new(&archive_path), &paths).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "inspect_modpack", info))
}

#[tauri::command]
pub async fn inst_add(
    payload: InstAddPayload,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<InstAddResult> {
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let mut registry = state.load_registry(&paths).map_err(to_core_err)?;
    let downloader = state.downloader(&resolved).map_err(to_core_err)?;
    let mirror = state.mirror();
    let sink = TauriEventSink::new(app);
    let comment_locale = state.comment_locale(&config);

    let cf_key = state.env.curseforge_api_key.clone();
    let (instance, warnings) = run_cancellable(&state, async move {
        let src_path = Path::new(&payload.source);
        let lower = payload.source.to_ascii_lowercase();
        let is_modpack = src_path.is_file()
            || lower.ends_with(".mrpack")
            || lower.ends_with(".zip")
            || lower.ends_with(".tar.gz")
            || lower.ends_with(".tgz")
            || lower.ends_with(".7z");

        if is_modpack {
            install_modpack(
                &ModpackInstallOptions {
                    archive_path: src_path,
                    instance_name: payload.name.as_deref(),
                    aliases: &[],
                    into_instance: None,
                    select_after: payload.select_after.unwrap_or(true),
                    force: payload.force.unwrap_or(false),
                    java_override: payload.java.as_deref(),
                    curseforge_api_key: cf_key.as_deref(),
                    comment_locale,
                },
                &paths,
                &config,
                &mut launcher_state,
                &mut registry,
                &downloader,
                &mirror,
                &sink,
            )
            .await
        } else {
            let loader = parse_loader(payload.loader.as_deref().unwrap_or("vanilla"));
            let inst = install_instance(
                &InstallRequest {
                    mc_version: &payload.source,
                    instance_name: payload.name.as_deref(),
                    aliases: &[],
                    loader,
                    loader_version: payload.loader_version.as_deref(),
                    isolated: payload.isolated.unwrap_or(true),
                    java_override: payload.java.as_deref(),
                    select_after: payload.select_after.unwrap_or(true),
                    force: payload.force.unwrap_or(false),
                    comment_locale,
                },
                &paths,
                &config,
                &mut launcher_state,
                &mut registry,
                &downloader,
                &mirror,
                &sink,
            )
            .await?;
            Ok((inst, Vec::new()))
        }
    })
    .await?;

    let (_, paths_after, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let pending_mods = PendingModsChecklist::load(
        &instance.instance_dir(&paths_after).join(PENDING_MODS_FILENAME),
    )
    .map(|p| p.items)
    .unwrap_or_default();

    Ok(CoreResponse::ok(
        "inst",
        "add",
        InstAddResult {
            instance,
            warnings,
            pending_mods,
        },
    ))
}

#[tauri::command]
pub async fn inst_set(
    target: String,
    payload: InstSetPayload,
    state: State<'_, GuiState>,
) -> CmdResult<InstanceConfig> {
    let _guard = state.write_lock.lock().await;
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let mut reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();

    let native_libs = if payload.lwjgl.is_some() || payload.openal.is_some() {
        Some(NativeLibsPatch {
            lwjgl: payload
                .lwjgl
                .as_deref()
                .map(NativeLibOverride::parse)
                .transpose()
                .map_err(to_core_err)?,
            openal: payload
                .openal
                .as_deref()
                .map(NativeLibOverride::parse)
                .transpose()
                .map_err(to_core_err)?,
        })
    } else {
        None
    };

    let clear_qp = payload.clear_qp.unwrap_or(false);
    let quick_play = if clear_qp
        || payload.qp_world.is_some()
        || payload.qp_server.is_some()
        || payload.qp_realms.is_some()
        || payload.qp_log.is_some()
    {
        Some(QuickPlayPatch {
            qp_log_file: payload.qp_log.map(|v| parse_nullable(&v)),
            qp_world: payload.qp_world.map(|v| parse_nullable(&v)),
            qp_server_address: payload.qp_server.map(|v| parse_nullable(&v)),
            qp_realms_id: payload.qp_realms.map(|v| parse_nullable(&v)),
            clear_all: clear_qp,
        })
    } else {
        None
    };

    let patch = InstanceConfigPatch {
        java_selection: payload.java_selection,
        java_auto_download: payload
            .java_auto_download
            .as_deref()
            .map(|v| parse_inh_bool("java_auto_download", v))
            .transpose()
            .map_err(to_core_err)?,
        max_memory_mb: payload
            .max_memory_mb
            .as_deref()
            .map(|v| parse_inh_u32("max_memory_mb", v))
            .transpose()
            .map_err(to_core_err)?,
        min_memory_mb: payload
            .min_memory_mb
            .as_deref()
            .map(|v| parse_inh_u32("min_memory_mb", v))
            .transpose()
            .map_err(to_core_err)?,
        extra_jvm_args: payload.extra_jvm_args.as_deref().map(parse_inh_args),
        isolated: payload.isolated,
        game_dir: payload.game_dir.as_deref().map(|raw| {
            let t = raw.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(PathBuf::from(t))
            }
        }),
        window_width: payload
            .window_width
            .as_deref()
            .map(|v| parse_inh_u32("window_width", v))
            .transpose()
            .map_err(to_core_err)?,
        window_height: payload
            .window_height
            .as_deref()
            .map(|v| parse_inh_u32("window_height", v))
            .transpose()
            .map_err(to_core_err)?,
        fullscreen: payload
            .fullscreen
            .as_deref()
            .map(|v| parse_inh_bool("fullscreen", v))
            .transpose()
            .map_err(to_core_err)?,
        fullscreen_width: payload
            .fullscreen_width
            .as_deref()
            .map(|v| parse_inh_u32("fullscreen_width", v))
            .transpose()
            .map_err(to_core_err)?,
        fullscreen_height: payload
            .fullscreen_height
            .as_deref()
            .map(|v| parse_inh_u32("fullscreen_height", v))
            .transpose()
            .map_err(to_core_err)?,
        graphics_backend: payload.graphics_backend.as_deref().map(|v| {
            let t = v.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("default") || t.eq_ignore_ascii_case("inherit") {
                None
            } else {
                Some(t.to_ascii_lowercase())
            }
        }),
        vulkan_validation: payload.vulkan_validation.map(Some),
        render_debug_labels: payload.render_debug_labels.map(Some),
        demo: payload.demo.map(Some),
        disable_multiplayer: payload.disable_multiplayer.map(Some),
        disable_chat: payload.disable_chat.map(Some),
        jfr_profile: payload.jfr_profile.map(Some),
        proxy_host: payload.proxy_host.as_deref().map(parse_nullable),
        proxy_port: payload
            .proxy_port
            .as_deref()
            .map(|v| {
                let parsed = parse_inh_u32("proxy_port", v)?;
                parsed
                    .map(|p| {
                        u16::try_from(p)
                            .map_err(|_| WmlError::Config("proxy_port must be between 1 and 65535".into()))
                    })
                    .transpose()
            })
            .transpose()
            .map_err(to_core_err)?,
        extra_game_args: payload.extra_game_args.as_deref().map(parse_inh_args),
        native_libs,
        quick_play,
    };

    let updated = InstanceConfig::patch_file(
        &inst.instance_config_path(&paths),
        &patch,
        &config,
        inst.isolated,
        state.comment_locale(&config),
    )
    .map_err(to_core_err)?;

    // Synchronize Minecraft 26.4+ preferredGraphicsBackend in options.txt immediately when graphics_backend changes.
    if patch.graphics_backend.is_some()
        && wml_core::launch::is_mc_version_at_least_26_4(&inst.minecraft_version)
    {
        let eff_game_dir = updated.game_dir.clone().unwrap_or_else(|| {
            let eff_iso = updated.isolated.unwrap_or(inst.isolated) && config.isolate_versions;
            if eff_iso {
                inst.instance_dir(&paths)
            } else {
                paths.data_dir.clone()
            }
        });
        let _ = wml_core::launch::apply_graphics_backend_to_options_txt(
            &eff_game_dir,
            updated.graphics_backend.as_deref(),
        );
    }

    if let Ok(entry) = reg.get_mut(&inst.name) {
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
        reg.save(&paths.instances_file()).map_err(to_core_err)?;
    }

    Ok(CoreResponse::ok("inst", "set", updated))
}

#[tauri::command]
pub async fn inst_check_upgrade(
    target: String,
    state: State<'_, GuiState>,
) -> CmdResult<LoaderUpgradeCheck> {
    let (_, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let mirror = state.mirror();
    let check = check_loader_upgrade(&inst, None, &dl, &mirror)
        .await
        .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "check_upgrade", check))
}

#[tauri::command]
pub async fn inst_upgrade(
    target: String,
    loader_version: Option<String>,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<LoaderUpgradeOutcome> {
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let mut reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let mirror = state.mirror();
    let sink = TauriEventSink::new(app);
    let outcome = upgrade_instance_loader(
        &inst.name,
        loader_version.as_deref(),
        &paths,
        &config,
        &mut reg,
        &dl,
        &mirror,
        &sink,
    )
    .await
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "update", outcome))
}

#[tauri::command]
pub async fn inst_remove(target: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let _guard = state.write_lock.lock().await;
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let mut reg = state.load_registry(&paths).map_err(to_core_err)?;
    let removed = reg.remove(&target).map_err(to_core_err)?;
    let dir = removed.instance_dir(&paths);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| to_core_err(WmlError::io_path(&dir, e)))?;
    }
    reg.save(&paths.instances_file()).map_err(to_core_err)?;
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    if launcher_state.selected_instance.as_deref() == Some(removed.name.as_str()) {
        launcher_state.selected_instance = reg.list_by_id().first().map(|i| i.name.clone());
        launcher_state.save(&paths.state_file()).map_err(to_core_err)?;
    }
    Ok(CoreResponse::ok("inst", "remove", removed.name))
}

#[tauri::command]
pub async fn inst_export_mrpack(
    target: String,
    output_path: String,
    name: Option<String>,
    pack_version: Option<String>,
    summary: Option<String>,
    include_local: bool,
    include_saves: bool,
    state: State<'_, GuiState>,
) -> CmdResult<MrpackExportReport> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let report = export_mrpack(
        &inst,
        &paths,
        config.isolate_versions,
        &MrpackExportOptions {
            output_path: PathBuf::from(output_path),
            name,
            pack_version: pack_version.unwrap_or_else(|| "1.0.0".into()),
            summary,
            include_local,
            include_saves,
        },
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "export", report))
}

#[tauri::command]
pub async fn inst_search_versions(
    snapshots: Option<bool>,
    old: Option<bool>,
    loader: Option<String>,
    mc: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<Vec<VersionCatalogItem>> {
    let (_, _, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let mirror = state.mirror();

    if let Some(loader_str) = loader.filter(|s| !s.eq_ignore_ascii_case("vanilla")) {
        let kind = parse_loader(&loader_str);
        let mc_ver = mc.unwrap_or_default();
        let list = list_loader_versions(kind, &mc_ver, &dl, &mirror)
            .await
            .map_err(to_core_err)?;
        let out = list
            .into_iter()
            .take(40)
            .map(|v| VersionCatalogItem {
                id: v.version,
                kind: if v.stable { "stable".into() } else { "beta".into() },
                release_time: String::new(),
            })
            .collect();
        return Ok(CoreResponse::ok("inst", "search", out));
    }

    let manifest = VersionManifest::fetch(&dl, &mirror)
        .await
        .map_err(to_core_err)?;
    let include_snapshots = snapshots.unwrap_or(false);
    let include_old = old.unwrap_or(false);
    let filter = if include_snapshots || include_old {
        VersionFilter::All
    } else {
        VersionFilter::Release
    };
    let out = manifest
        .filter(filter, None, None)
        .into_iter()
        .filter(|v| {
            if v.version_type == "release" {
                true
            } else if v.version_type == "snapshot" {
                include_snapshots
            } else {
                include_old
            }
        })
        .take(80)
        .map(|v| VersionCatalogItem {
            id: v.id.clone(),
            kind: v.version_type.clone(),
            release_time: v.release_time.chars().take(10).collect(),
        })
        .collect();
    Ok(CoreResponse::ok("inst", "search", out))
}

#[derive(Debug, Clone, Serialize)]
pub struct LaunchPreflightIssue {
    pub code: String,
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_java_major: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found_java_major: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_java_component: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_mods_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaunchPreflightReport {
    pub ok: bool,
    pub instance_name: String,
    pub minecraft_version: String,
    pub loader: String,
    pub required_java_major: u32,
    pub issues: Vec<LaunchPreflightIssue>,
}

#[tauri::command]
pub async fn inst_preflight(
    target: String,
    state: State<'_, GuiState>,
) -> CmdResult<LaunchPreflightReport> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();

    let mut issues = Vec::new();
    let mut required_java_major = 21u32;

    if inst.state != InstallState::Ready {
        issues.push(LaunchPreflightIssue {
            code: "instance_not_ready".into(),
            severity: "blocking".into(),
            required_java_major: None,
            found_java_major: None,
            suggested_java_component: None,
            pending_mods_count: None,
            max_memory_mb: None,
            detail: Some(inst.state.to_string()),
        });
    }

    // 1. Account check
    let accounts = state.accounts.list_summaries().unwrap_or_default();
    let has_account = launcher_state
        .selected_account
        .as_deref()
        .is_some_and(|sel| accounts.iter().any(|a| a.username == sel))
        || !accounts.is_empty();
    if !has_account {
        issues.push(LaunchPreflightIssue {
            code: "no_account".into(),
            severity: "blocking".into(),
            required_java_major: None,
            found_java_major: None,
            suggested_java_component: None,
            pending_mods_count: None,
            max_memory_mb: None,
            detail: None,
        });
    }

    let inst_cfg = InstanceConfig::load_if_exists(&inst.instance_config_path(&paths))
        .map_err(to_core_err)?;
    let ovr = inst_cfg.as_ref().map(InstanceConfig::to_overrides);
    let launch_cfg = LaunchConfig::resolve(
        &LaunchCliOverrides::default(),
        &state.env,
        &inst,
        ovr.as_ref(),
        &config,
    );

    // 2. Version metadata & Java compatibility check
    if let Ok(version) = VersionMetadata::load_file(&inst.version_json_path(&paths)) {
        required_java_major = version.required_java_major();
        let required_comp = version
            .java_version
            .as_ref()
            .map(|j| j.component.as_str())
            .filter(|s| !s.trim().is_empty());

        match lookup_local_or_managed_java(
            &launch_cfg.java_preference,
            required_java_major,
            required_comp,
            &paths,
        ) {
            Ok(LocalJavaLookup::Exact(rt)) => {
                if rt.major_version < required_java_major {
                    issues.push(LaunchPreflightIssue {
                        code: "java_too_old".into(),
                        severity: "blocking".into(),
                        required_java_major: Some(required_java_major),
                        found_java_major: Some(rt.major_version),
                        suggested_java_component: Some(
                            required_comp
                                .unwrap_or_else(|| wml_core::java::component_for_major(required_java_major))
                                .to_string(),
                        ),
                        pending_mods_count: None,
                        max_memory_mb: None,
                        detail: Some(rt.path.display().to_string()),
                    });
                }
            }
            Ok(LocalJavaLookup::CompatibleFallback {
                runtime,
                target_major,
                suggested_component,
            }) => {
                if runtime.major_version < target_major {
                    issues.push(LaunchPreflightIssue {
                        code: "java_too_old".into(),
                        severity: "blocking".into(),
                        required_java_major: Some(target_major),
                        found_java_major: Some(runtime.major_version),
                        suggested_java_component: Some(suggested_component),
                        pending_mods_count: None,
                        max_memory_mb: None,
                        detail: Some(runtime.path.display().to_string()),
                    });
                }
            }
            Ok(LocalJavaLookup::Missing {
                target_major,
                suggested_component,
            }) => {
                issues.push(LaunchPreflightIssue {
                    code: "java_missing".into(),
                    severity: "blocking".into(),
                    required_java_major: Some(target_major),
                    found_java_major: None,
                    suggested_java_component: Some(suggested_component),
                    pending_mods_count: None,
                    max_memory_mb: None,
                    detail: None,
                });
            }
            Err(err) => {
                issues.push(LaunchPreflightIssue {
                    code: "java_missing".into(),
                    severity: "blocking".into(),
                    required_java_major: Some(required_java_major),
                    found_java_major: None,
                    suggested_java_component: Some(
                        wml_core::java::component_for_major(required_java_major).to_string(),
                    ),
                    pending_mods_count: None,
                    max_memory_mb: None,
                    detail: Some(err.to_string()),
                });
            }
        }
    }

    // 3. Pending restricted CurseForge mods
    let pending_count = PendingModsChecklist::load(
        &inst.instance_dir(&paths).join(PENDING_MODS_FILENAME),
    )
    .map(|p| p.items.len())
    .unwrap_or(0);
    if pending_count > 0 {
        issues.push(LaunchPreflightIssue {
            code: "pending_curseforge_mods".into(),
            severity: "warning".into(),
            required_java_major: None,
            found_java_major: None,
            suggested_java_component: None,
            pending_mods_count: Some(pending_count),
            max_memory_mb: None,
            detail: None,
        });
    }

    // 4. Memory sanity check (modded instance with < 1024 MiB or min > max)
    if (inst.loader != LoaderKind::Vanilla && launch_cfg.max_memory_mb < 1024)
        || launch_cfg.min_memory_mb > launch_cfg.max_memory_mb
    {
        issues.push(LaunchPreflightIssue {
            code: "low_memory".into(),
            severity: "warning".into(),
            required_java_major: None,
            found_java_major: None,
            suggested_java_component: None,
            pending_mods_count: None,
            max_memory_mb: Some(launch_cfg.max_memory_mb),
            detail: Some(format!(
                "Xms={} MiB, Xmx={} MiB",
                launch_cfg.min_memory_mb, launch_cfg.max_memory_mb
            )),
        });
    }

    // 5. Custom native library path existence check
    if launch_cfg.native_libs.lwjgl == NativeLibMode::Custom {
        let missing = launch_cfg
            .native_libs
            .lwjgl_path
            .as_ref()
            .map(|p| !p.exists())
            .unwrap_or(true);
        if missing {
            issues.push(LaunchPreflightIssue {
                code: "invalid_native_lib".into(),
                severity: "blocking".into(),
                required_java_major: None,
                found_java_major: None,
                suggested_java_component: None,
                pending_mods_count: None,
                max_memory_mb: None,
                detail: Some("LWJGL".into()),
            });
        }
    }
    if launch_cfg.native_libs.openal == NativeLibMode::Custom {
        let missing = launch_cfg
            .native_libs
            .openal_path
            .as_ref()
            .map(|p| !p.exists())
            .unwrap_or(true);
        if missing {
            issues.push(LaunchPreflightIssue {
                code: "invalid_native_lib".into(),
                severity: "blocking".into(),
                required_java_major: None,
                found_java_major: None,
                suggested_java_component: None,
                pending_mods_count: None,
                max_memory_mb: None,
                detail: Some("OpenAL".into()),
            });
        }
    }

    Ok(CoreResponse::ok(
        "inst",
        "preflight",
        LaunchPreflightReport {
            ok: issues.is_empty(),
            instance_name: inst.name,
            minecraft_version: inst.minecraft_version,
            loader: inst.loader.to_string(),
            required_java_major,
            issues,
        },
    ))
}

#[tauri::command]
pub async fn inst_launch(
    target: String,
    allow_incompatible_java: Option<bool>,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<RunningGameSnapshot> {
    let allow_incompat = allow_incompatible_java.unwrap_or(false);
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let mut reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    if inst.state != InstallState::Ready {
        return Err(to_core_err(WmlError::Launch(format!(
            "Instance '{}' is not ready (state: {}).",
            inst.name, inst.state
        ))));
    }

    let child_pid = Arc::new(AtomicU32::new(0));

    // Reserve launch slot atomically BEFORE Java/asset downloads so concurrent Launch clicks cannot race.
    {
        let mut guard = state.running_game.lock().await;
        if let Some(running) = guard.as_ref() {
            return Err(to_core_err(WmlError::Launch(format!(
                "Instance '{}' is already running or starting.",
                running.instance_name
            ))));
        }
        *guard = Some(RunningGameHandle {
            instance_name: inst.name.clone(),
            stop_tx: None,
            child_pid: child_pid.clone(),
        });
    }

    let _ = app.emit(
        "wml://game-state",
        GameLifecycleEvent {
            state: "launching".into(),
            instance: inst.name.clone(),
            exit_code: None,
            bundle_path: None,
            error: None,
        },
    );

    let prep_result: wml_core::error::Result<_> = async {
        let inst_cfg = InstanceConfig::load_if_exists(&inst.instance_config_path(&paths))?;
        let ovr = inst_cfg.as_ref().map(InstanceConfig::to_overrides);
        let launch_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &state.env,
            &inst,
            ovr.as_ref(),
            &config,
        );

        let version = VersionMetadata::load_file(&inst.version_json_path(&paths))?;
        let account = state.ensure_valid_account(&config, &launcher_state).await?;

        let dl = state.downloader(&resolved)?;
        let mirror = state.mirror();
        let sink = TauriEventSink::new(app.clone());

        let required_java = version.required_java_major();
        let required_comp = version
            .java_version
            .as_ref()
            .map(|j| j.component.as_str())
            .filter(|s| !s.trim().is_empty());
        let java = resolve_java_smart(&JavaResolveRequest {
            preference: &launch_cfg.java_preference,
            required_major: required_java,
            required_component: required_comp,
            auto_download: launch_cfg.java_auto_download,
            paths: &paths,
            downloader: Some(&dl),
            sink: &sink,
        })
        .await?;

        if !allow_incompat && java.major_version < required_java {
            return Err(WmlError::InvalidJava {
                path: java.path.clone(),
                reason: format!(
                    "Minecraft {} requires Java {}, but only Java {} was found ({}). Install official Java {} in Tools -> Java or enable auto-download.",
                    inst.minecraft_version,
                    required_java,
                    java.major_version,
                    java.path.display(),
                    required_java
                ),
            });
        }

        let game_dir = launch_cfg.game_dir.clone().unwrap_or_else(|| {
            if launch_cfg.isolate {
                inst.instance_dir(&paths)
            } else {
                paths.data_dir.clone()
            }
        });
        if wml_core::launch::is_mc_version_at_least_26_4(&inst.minecraft_version)
            && launch_cfg.graphics_backend.is_some()
        {
            let _ = wml_core::launch::apply_graphics_backend_to_options_txt(
                &game_dir,
                launch_cfg.graphics_backend.as_deref(),
            );
        }
        ensure_version_files(
            &version,
            &inst.minecraft_version,
            &inst.name,
            &paths,
            &game_dir,
            &dl,
            &mirror,
            &sink,
        )
        .await?;

        let plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst,
            version: &version,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &account,
        })?;
        Ok((java, plan))
    }
    .await;

    let (java, plan) = match prep_result {
        Ok(pair) => pair,
        Err(err) => {
            let mut guard = state.running_game.lock().await;
            *guard = None;
            let _ = app.emit(
                "wml://game-state",
                GameLifecycleEvent {
                    state: "stopped".into(),
                    instance: inst.name.clone(),
                    exit_code: None,
                    bundle_path: None,
                    error: None,
                },
            );
            return Err(to_core_err(err));
        }
    };

    if let Ok(entry) = reg.get_mut(&inst.name) {
        entry.last_played = Some(chrono::Utc::now());
        let _ = reg.save(&paths.instances_file());
    }

    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    {
        let mut guard = state.running_game.lock().await;
        *guard = Some(RunningGameHandle {
            instance_name: inst.name.clone(),
            stop_tx: Some(stop_tx),
            child_pid: child_pid.clone(),
        });
    }

    let inst_name = inst.name.clone();
    let _ = app.emit(
        "wml://game-state",
        GameLifecycleEvent {
            state: "running".into(),
            instance: inst_name.clone(),
            exit_code: None,
            bundle_path: None,
            error: None,
        },
    );

    let running_arc = state.running_game.clone();
    let log_session = state.log_session.clone();
    let app_bg = app.clone();
    let pid_bg = child_pid.clone();

    tokio::spawn(async move {
        let sink_bg = TauriEventSink::new(app_bg.clone());
        let res = run_minecraft_with_stop_and_pid(
            &RunOptions {
                instance: &inst,
                java: &java,
                plan: &plan,
                paths: &paths,
                log_session: &log_session,
                with_log: true,
                sink: &sink_bg,
            },
            Some(stop_rx),
            Some(pid_bg),
        )
        .await;

        {
            let mut guard = running_arc.lock().await;
            *guard = None;
        }

        match res {
            Ok(outcome) => {
                let _ = app_bg.emit(
                    "wml://game-state",
                    GameLifecycleEvent {
                        state: "stopped".into(),
                        instance: inst.name,
                        exit_code: Some(outcome.exit_code),
                        bundle_path: None,
                        error: None,
                    },
                );
            }
            Err(err) => {
                let (code, bundle_path) = match &err {
                    WmlError::GameCrashed { code, bundle_path } => (
                        Some(*code),
                        bundle_path.as_ref().map(|p| p.display().to_string()),
                    ),
                    _ => (None, None),
                };
                let _ = app_bg.emit(
                    "wml://game-state",
                    GameLifecycleEvent {
                        state: "crashed".into(),
                        instance: inst.name,
                        exit_code: code,
                        bundle_path,
                        error: Some(CoreError::from(&err)),
                    },
                );
            }
        }
    });

    Ok(CoreResponse::ok(
        "inst",
        "run",
        RunningGameSnapshot {
            running: true,
            instance: Some(inst_name),
        },
    ))
}

#[tauri::command]
pub async fn inst_stop(state: State<'_, GuiState>) -> CmdResult<bool> {
    let (tx_opt, pid) = {
        let mut guard = state.running_game.lock().await;
        if let Some(handle) = guard.as_mut() {
            let pid = handle.child_pid.load(Ordering::SeqCst);
            (handle.stop_tx.take(), pid)
        } else {
            (None, 0)
        }
    };

    let mut acted = false;
    if let Some(tx) = tx_opt {
        let _ = tx.send(());
        acted = true;
    }
    if pid != 0 {
        // Kill entire Java/Minecraft process tree immediately on a blocking thread
        let _ = tokio::task::spawn_blocking(move || force_kill_process_tree(pid)).await;
        acted = true;
    }
    Ok(CoreResponse::ok("inst", "stop", acted))
}

// ── Mods, Worlds, Servers, Resource Packs & Shaders ──────────────────────────

#[tauri::command]
pub async fn mod_list(target: String, state: State<'_, GuiState>) -> CmdResult<ModListPayload> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let inst_dir = inst.instance_dir(&paths);
    let mods = list_installed_mods(&game_dir.join("mods"), &inst_dir.join("mods-meta.json"))
        .map_err(to_core_err)?;
    let pending_mods = PendingModsChecklist::load(&inst_dir.join(PENDING_MODS_FILENAME))
        .map(|p| p.items)
        .unwrap_or_default();
    Ok(CoreResponse::ok(
        "inst",
        "mod.list",
        ModListPayload {
            instance: inst.name,
            mods,
            pending_mods,
        },
    ))
}

#[tauri::command]
pub async fn mod_search(
    target: String,
    query: String,
    offset: Option<usize>,
    limit: Option<usize>,
    state: State<'_, GuiState>,
) -> CmdResult<ModSearchPage> {
    let (_, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let page = search_modrinth_mods_page(
        &query,
        &inst.minecraft_version,
        inst.loader,
        offset.unwrap_or(0),
        limit.unwrap_or(15),
        &dl,
    )
    .await
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "mod.search", page))
}

#[tauri::command]
pub async fn mod_add(
    target: String,
    mods: Vec<String>,
    install_deps: Option<bool>,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<wml_core::inst::AddModOutcome> {
    let _guard = state.write_lock.lock().await;
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let sink = TauriEventSink::new(app);
    let mods_dir = game_dir.join("mods");
    let meta_path = inst.instance_dir(&paths).join("mods-meta.json");
    let with_deps = install_deps.unwrap_or(true);
    let outcome = run_cancellable(&state, async move {
        add_mods(&mods, &inst, &mods_dir, &meta_path, with_deps, &dl, &sink).await
    })
    .await?;
    Ok(CoreResponse::ok("inst", "mod.add", outcome))
}

#[tauri::command]
pub async fn mod_update(
    target: String,
    name: Option<String>,
    check_only: bool,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<Vec<wml_core::inst::ModUpdateStatus>> {
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let sink = TauriEventSink::new(app);
    let statuses = update_mods(
        name.as_deref(),
        &inst,
        &game_dir.join("mods"),
        &inst.instance_dir(&paths).join("mods-meta.json"),
        check_only,
        &dl,
        &sink,
    )
    .await
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "mod.update", statuses))
}

#[tauri::command]
pub async fn mod_toggle(
    target: String,
    name: String,
    enabled: bool,
    state: State<'_, GuiState>,
) -> CmdResult<wml_core::inst::InstalledMod> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let updated = set_mod_enabled(
        &name,
        enabled,
        &game_dir.join("mods"),
        &inst.instance_dir(&paths).join("mods-meta.json"),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "mod.toggle", updated))
}

#[tauri::command]
pub async fn mod_remove(
    target: String,
    name: String,
    state: State<'_, GuiState>,
) -> CmdResult<wml_core::inst::InstalledMod> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let removed = remove_mod(
        &name,
        &game_dir.join("mods"),
        &inst.instance_dir(&paths).join("mods-meta.json"),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "mod.remove", removed))
}

#[tauri::command]
pub async fn mod_pending_sync(
    target: String,
    extra_dir: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<PendingModsReport> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let pending_path = inst.instance_dir(&paths).join(PENDING_MODS_FILENAME);
    let mut checklist = PendingModsChecklist::load(&pending_path).map_err(to_core_err)?;
    let mut scan_dirs = Vec::new();
    if let Some(d) = extra_dir.filter(|s| !s.trim().is_empty()) {
        scan_dirs.push(PathBuf::from(d));
    }
    if let Some(dl) = user_downloads_dir() {
        if !scan_dirs.contains(&dl) {
            scan_dirs.push(dl);
        }
    }
    let (report, remaining) =
        sync_pending_mods(&checklist.items, &game_dir, &scan_dirs).map_err(to_core_err)?;
    checklist.items = remaining;
    checklist.save_or_remove(&pending_path).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "mod.fix", report))
}

#[tauri::command]
pub async fn world_list(target: String, state: State<'_, GuiState>) -> CmdResult<Vec<WorldInfo>> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let worlds = list_worlds(&resolve_effective_game_dir(&inst, &paths, &config)).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "world.list", worlds))
}

#[tauri::command]
pub async fn world_export(
    target: String,
    world: String,
    output_path: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<PathBuf> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let out_ref = output_path.as_deref().map(Path::new);
    let (_, dest) = backup_world(
        &resolve_effective_game_dir(&inst, &paths, &config),
        &inst.instance_dir(&paths),
        &world,
        out_ref,
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "world.export", dest))
}

#[tauri::command]
pub async fn world_remove(
    target: String,
    world: String,
    state: State<'_, GuiState>,
) -> CmdResult<WorldInfo> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let removed =
        remove_world(&resolve_effective_game_dir(&inst, &paths, &config), &world).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "world.remove", removed))
}

#[tauri::command]
pub async fn server_list(
    target: String,
    state: State<'_, GuiState>,
) -> CmdResult<Vec<ServerEntry>> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let servers =
        list_servers(&resolve_effective_game_dir(&inst, &paths, &config)).map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "server.list", servers))
}

#[tauri::command]
pub async fn server_add(
    target: String,
    name: String,
    address: String,
    textures: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<ServerEntry> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let accept = match textures.as_deref() {
        Some("enabled") => Some(true),
        Some("disabled") => Some(false),
        _ => None,
    };
    let entry = add_server(
        &resolve_effective_game_dir(&inst, &paths, &config),
        &name,
        &address,
        accept,
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "server.add", entry))
}

#[tauri::command]
pub async fn server_remove(
    target: String,
    query: String,
    state: State<'_, GuiState>,
) -> CmdResult<ServerEntry> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let removed = remove_server(&resolve_effective_game_dir(&inst, &paths, &config), &query)
        .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "server.remove", removed))
}

#[tauri::command]
pub async fn pack_list(
    target: String,
    kind: String,
    state: State<'_, GuiState>,
) -> CmdResult<Vec<ContentPackEntry>> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let pack_kind = parse_pack_kind(&kind);
    let list = list_content_packs(
        pack_kind,
        &resolve_effective_game_dir(&inst, &paths, &config),
        &inst.instance_dir(&paths),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "pack.list", list))
}

#[tauri::command]
pub async fn pack_search(
    target: String,
    kind: String,
    query: String,
    offset: Option<usize>,
    limit: Option<usize>,
    state: State<'_, GuiState>,
) -> CmdResult<ModSearchPage> {
    let (_, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let page = search_content_packs_page(
        parse_pack_kind(&kind),
        &query,
        &inst.minecraft_version,
        offset.unwrap_or(0),
        limit.unwrap_or(15),
        &dl,
    )
    .await
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "pack.search", page))
}

#[tauri::command]
pub async fn pack_add(
    target: String,
    kind: String,
    packs: Vec<String>,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<wml_core::inst::AddContentPacksOutcome> {
    let _guard = state.write_lock.lock().await;
    let (config, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let sink = TauriEventSink::new(app);
    let pack_kind = parse_pack_kind(&kind);
    let game_dir = resolve_effective_game_dir(&inst, &paths, &config);
    let inst_dir = inst.instance_dir(&paths);
    let mc_ver = inst.minecraft_version.clone();
    let outcome = run_cancellable(&state, async move {
        add_content_packs(pack_kind, &packs, &mc_ver, &game_dir, &inst_dir, &dl, &sink).await
    })
    .await?;
    Ok(CoreResponse::ok("inst", "pack.add", outcome))
}

#[tauri::command]
pub async fn pack_toggle(
    target: String,
    kind: String,
    name: String,
    enabled: bool,
    state: State<'_, GuiState>,
) -> CmdResult<ContentPackEntry> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let updated = set_content_pack_enabled(
        parse_pack_kind(&kind),
        &name,
        enabled,
        &resolve_effective_game_dir(&inst, &paths, &config),
        &inst.instance_dir(&paths),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "pack.toggle", updated))
}

#[tauri::command]
pub async fn pack_remove(
    target: String,
    kind: String,
    name: String,
    state: State<'_, GuiState>,
) -> CmdResult<ContentPackEntry> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = reg.resolve(&target).map_err(to_core_err)?.clone();
    let removed = remove_content_pack(
        parse_pack_kind(&kind),
        &name,
        &resolve_effective_game_dir(&inst, &paths, &config),
        &inst.instance_dir(&paths),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("inst", "pack.remove", removed))
}

// ── Auth & Official 2D Skins / Capes / Wardrobe ──────────────────────────────

#[tauri::command]
pub async fn auth_login(
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<AccountSummary> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let client_id = resolve_client_id(
        config.msa_client_id.as_deref(),
        state.env.msa_client_id.as_deref(),
    )
    .map_err(to_core_err)?;
    let sink = TauriEventSink::new(app);
    let account = login_microsoft_device_code(&client_id, &sink)
        .await
        .map_err(to_core_err)?;
    let outcome = state.accounts.save_account(&account).map_err(to_core_err)?;
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    launcher_state.selected_account = Some(account.username.clone());
    launcher_state.save(&paths.state_file()).map_err(to_core_err)?;

    let summary = state
        .accounts
        .list_summaries()
        .map_err(to_core_err)?
        .into_iter()
        .find(|a| a.username == account.username)
        .unwrap_or(AccountSummary {
            username: account.username,
            uuid: account.uuid,
            xuid: account.xuid,
            expires_at: account.expires_at,
            ownership_verified: account.ownership_verified,
            storage: outcome.backend,
        });
    let mut resp = CoreResponse::ok("auth", "login", summary);
    if let Some(n) = outcome.first_fallback_notice {
        resp = resp.with_notice(n);
    }
    Ok(resp)
}

#[tauri::command]
pub async fn auth_use(account: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let _guard = state.write_lock.lock().await;
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let summaries = state.accounts.list_summaries().map_err(to_core_err)?;
    let found = summaries
        .into_iter()
        .find(|a| a.username.eq_ignore_ascii_case(&account) || a.uuid == account)
        .ok_or_else(|| to_core_err(WmlError::Account(format!("Account '{account}' not found"))))?;
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    launcher_state.selected_account = Some(found.username.clone());
    launcher_state.save(&paths.state_file()).map_err(to_core_err)?;
    Ok(CoreResponse::ok("auth", "use", found.username))
}

#[tauri::command]
pub async fn auth_logout(account: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let _guard = state.write_lock.lock().await;
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let removed = state
        .accounts
        .remove_account(&account)
        .map_err(to_core_err)?
        .ok_or_else(|| to_core_err(WmlError::Account(format!("Account '{account}' not found"))))?;
    let mut launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    if launcher_state.selected_account.as_deref() == Some(removed.username.as_str()) {
        let rest = state.accounts.list_summaries().map_err(to_core_err)?;
        launcher_state.selected_account = rest.first().map(|a| a.username.clone());
        launcher_state.save(&paths.state_file()).map_err(to_core_err)?;
    }
    Ok(CoreResponse::ok("auth", "logout", removed.username))
}

#[tauri::command]
pub async fn auth_refresh(account: Option<String>, state: State<'_, GuiState>) -> CmdResult<String> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = match account.as_deref() {
        Some(q) => state.accounts.load_account(q).map_err(to_core_err)?,
        None => state
            .accounts
            .active_account(launcher_state.selected_account.as_deref())
            .map_err(to_core_err)?,
    };
    let client_id = resolve_client_id(
        config.msa_client_id.as_deref(),
        state.env.msa_client_id.as_deref(),
    )
    .map_err(to_core_err)?;
    let refreshed = refresh_microsoft_account(&client_id, &acc.refresh_token)
        .await
        .map_err(to_core_err)?;
    let _ = state.accounts.save_account(&refreshed).map_err(to_core_err)?;
    Ok(CoreResponse::ok("auth", "update", refreshed.username))
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedSkinProfileDisk {
    fetched_at_unix: i64,
    profile: MinecraftSkinProfile,
}

const AVATAR_CACHE_TTL_SECS: i64 = 6 * 3600;

#[tauri::command]
pub async fn skin_profile(
    force_refresh: Option<bool>,
    state: State<'_, GuiState>,
) -> CmdResult<SkinProfileData> {
    let force = force_refresh.unwrap_or(false);
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;

    // Resolve active player summary (UUID + username) even if access_token is expired or Client ID is absent locally.
    let summaries = state.accounts.list_summaries().map_err(to_core_err)?;
    let summary = launcher_state
        .selected_account
        .as_deref()
        .and_then(|sel| {
            summaries
                .iter()
                .find(|a| a.username.eq_ignore_ascii_case(sel))
        })
        .or_else(|| summaries.first())
        .cloned()
        .ok_or_else(|| to_core_err(WmlError::AuthenticationRequired))?;

    let avatar_cache_dir = paths.cache_dir.join("avatars");
    let clean_uuid: String = summary.uuid.chars().filter(|c| *c != '-').collect();
    let cache_png = avatar_cache_dir.join(format!("{clean_uuid}.png"));
    let cache_meta = avatar_cache_dir.join(format!("{clean_uuid}.json"));
    let now_unix = chrono::Utc::now().timestamp();

    let cached_disk: Option<(CachedSkinProfileDisk, Option<String>)> = fs::read_to_string(&cache_meta)
        .ok()
        .and_then(|raw| serde_json::from_str::<CachedSkinProfileDisk>(&raw).ok())
        .map(|meta| (meta, read_cached_avatar_data_url(&cache_png)));

    // 0. Fast-path: return local cache immediately when fresh (< 6h) and not force-refreshing!
    if !force {
        if let Some((meta, Some(data_url))) = &cached_disk {
            if now_unix.saturating_sub(meta.fetched_at_unix) < AVATAR_CACHE_TTL_SECS {
                return Ok(CoreResponse::ok(
                    "auth",
                    "skin.profile",
                    SkinProfileData {
                        profile: meta.profile.clone(),
                        active_skin_data_url: Some(data_url.clone()),
                    },
                ));
            }
        }
    }

    // 1. Fetch live profile (prefer authenticated Minecraft Services for full cape inventory, fallback to SessionServer)
    let live_profile_res = match state.ensure_valid_account(&config, &launcher_state).await {
        Ok(acc) => match fetch_skin_profile(&acc.access_token).await {
            Ok(p) => Ok(p),
            Err(_) => fetch_public_skin_profile_by_uuid(&summary.uuid).await,
        },
        Err(_) => fetch_public_skin_profile_by_uuid(&summary.uuid).await,
    };

    let profile = match live_profile_res {
        Ok(p) => p,
        Err(err) => {
            // Network unavailable: gracefully fall back to cached profile + cached PNG!
            if let Some((meta, cached_url)) = cached_disk {
                return Ok(CoreResponse::ok(
                    "auth",
                    "skin.profile",
                    SkinProfileData {
                        profile: meta.profile,
                        active_skin_data_url: cached_url,
                    },
                ));
            }
            return Err(to_core_err(err));
        }
    };

    let active_skin_data_url = match profile.active_skin.as_ref() {
        Some(s) => match fetch_texture_data_url(&s.url).await {
            Ok(data_url) => {
                if let Some(b64) = data_url.strip_prefix("data:image/png;base64,") {
                    use base64::Engine as _;
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                        let _ = fs::create_dir_all(&avatar_cache_dir);
                        let _ = fs::write(&cache_png, bytes);
                    }
                }
                Some(data_url)
            }
            Err(_) => read_cached_avatar_data_url(&cache_png),
        },
        None => read_cached_avatar_data_url(&cache_png),
    };

    let _ = fs::create_dir_all(&avatar_cache_dir);
    if let Ok(meta_json) = serde_json::to_string(&CachedSkinProfileDisk {
        fetched_at_unix: now_unix,
        profile: profile.clone(),
    }) {
        let _ = fs::write(&cache_meta, meta_json);
    }

    Ok(CoreResponse::ok(
        "auth",
        "skin.profile",
        SkinProfileData {
            profile,
            active_skin_data_url,
        },
    ))
}

fn read_cached_avatar_data_url(path: &Path) -> Option<String> {
    use base64::Engine as _;
    let bytes = fs::read(path).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:image/png;base64,{b64}"))
}

fn persist_avatar_cache(
    paths: &wml_core::config::StoragePaths,
    uuid: &str,
    profile: &MinecraftSkinProfile,
    data_url: Option<&str>,
    clear_png_if_none: bool,
) {
    let avatar_cache_dir = paths.cache_dir.join("avatars");
    let clean_uuid: String = uuid.chars().filter(|c| *c != '-').collect();
    let cache_png = avatar_cache_dir.join(format!("{clean_uuid}.png"));
    let cache_meta = avatar_cache_dir.join(format!("{clean_uuid}.json"));
    let _ = fs::create_dir_all(&avatar_cache_dir);

    if let Some(url) = data_url {
        if let Some(b64) = url.strip_prefix("data:image/png;base64,") {
            use base64::Engine as _;
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                let _ = fs::write(&cache_png, bytes);
            }
        }
    } else if clear_png_if_none {
        let _ = fs::remove_file(&cache_png);
    }

    if let Ok(meta_json) = serde_json::to_string(&CachedSkinProfileDisk {
        fetched_at_unix: chrono::Utc::now().timestamp(),
        profile: profile.clone(),
    }) {
        let _ = fs::write(&cache_meta, meta_json);
    }
}

#[tauri::command]
pub async fn skin_upload(
    png_path: String,
    variant: String,
    state: State<'_, GuiState>,
) -> CmdResult<SkinProfileData> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = state
        .ensure_valid_account(&config, &launcher_state)
        .await
        .map_err(to_core_err)?;
    let var: SkinVariant = variant.parse().map_err(to_core_err)?;
    let local_png_data_url = read_cached_avatar_data_url(Path::new(&png_path));
    let profile = upload_skin_file(&acc.access_token, Path::new(&png_path), var)
        .await
        .map_err(to_core_err)?;
    // Prefer the exact uploaded local PNG bytes immediately (zero Mojang CDN lag), falling back to remote fetch.
    let active_skin_data_url = match local_png_data_url {
        Some(url) => Some(url),
        None => match profile.active_skin.as_ref() {
            Some(s) => fetch_texture_data_url(&s.url).await.ok(),
            None => None,
        },
    };
    persist_avatar_cache(
        &paths,
        &acc.uuid,
        &profile,
        active_skin_data_url.as_deref(),
        false,
    );
    Ok(CoreResponse::ok(
        "auth",
        "skin.upload",
        SkinProfileData {
            profile,
            active_skin_data_url,
        },
    ))
}

#[tauri::command]
pub async fn skin_reset(state: State<'_, GuiState>) -> CmdResult<SkinProfileData> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = state
        .ensure_valid_account(&config, &launcher_state)
        .await
        .map_err(to_core_err)?;
    reset_skin(&acc.access_token).await.map_err(to_core_err)?;
    let profile = fetch_skin_profile(&acc.access_token)
        .await
        .map_err(to_core_err)?;
    let active_skin_data_url = match profile.active_skin.as_ref() {
        Some(s) => fetch_texture_data_url(&s.url).await.ok(),
        None => None,
    };
    persist_avatar_cache(
        &paths,
        &acc.uuid,
        &profile,
        active_skin_data_url.as_deref(),
        true,
    );
    Ok(CoreResponse::ok(
        "auth",
        "skin.reset",
        SkinProfileData {
            profile,
            active_skin_data_url,
        },
    ))
}

#[tauri::command]
pub async fn cape_set(cape_id: String, state: State<'_, GuiState>) -> CmdResult<MinecraftSkinProfile> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = state
        .ensure_valid_account(&config, &launcher_state)
        .await
        .map_err(to_core_err)?;
    let profile = set_active_cape(&acc.access_token, &cape_id)
        .await
        .map_err(to_core_err)?;
    persist_avatar_cache(&paths, &acc.uuid, &profile, None, false);
    Ok(CoreResponse::ok("auth", "cape.set", profile))
}

#[tauri::command]
pub async fn cape_hide(state: State<'_, GuiState>) -> CmdResult<MinecraftSkinProfile> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = state
        .ensure_valid_account(&config, &launcher_state)
        .await
        .map_err(to_core_err)?;
    let profile = hide_active_cape(&acc.access_token)
        .await
        .map_err(to_core_err)?;
    persist_avatar_cache(&paths, &acc.uuid, &profile, None, false);
    Ok(CoreResponse::ok("auth", "cape.hide", profile))
}

#[tauri::command]
pub async fn wardrobe_list(state: State<'_, GuiState>) -> CmdResult<Vec<WardrobeSkinItem>> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let skins_dir = paths.skins_dir();
    let entries = list_wardrobe_skins(&skins_dir).map_err(to_core_err)?;
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Ok(data_url) = wardrobe_skin_data_url(&skins_dir, &entry) {
            items.push(WardrobeSkinItem { entry, data_url });
        }
    }
    Ok(CoreResponse::ok("auth", "wardrobe.list", items))
}

#[tauri::command]
pub async fn wardrobe_import(
    png_path: String,
    name: Option<String>,
    variant: String,
    state: State<'_, GuiState>,
) -> CmdResult<WardrobeSkinItem> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let skins_dir = paths.skins_dir();
    let var: SkinVariant = variant.parse().map_err(to_core_err)?;
    let entry = import_wardrobe_skin(&skins_dir, Path::new(&png_path), name.as_deref(), var)
        .map_err(to_core_err)?;
    let data_url = wardrobe_skin_data_url(&skins_dir, &entry).map_err(to_core_err)?;
    Ok(CoreResponse::ok(
        "auth",
        "wardrobe.import",
        WardrobeSkinItem { entry, data_url },
    ))
}

#[tauri::command]
pub async fn wardrobe_remove(id: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let removed = remove_wardrobe_skin(&paths.skins_dir(), &id).map_err(to_core_err)?;
    Ok(CoreResponse::ok("auth", "wardrobe.remove", removed.id))
}

#[tauri::command]
pub async fn wardrobe_apply(
    id: String,
    state: State<'_, GuiState>,
) -> CmdResult<SkinProfileData> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let acc = state
        .ensure_valid_account(&config, &launcher_state)
        .await
        .map_err(to_core_err)?;
    let skins_dir = paths.skins_dir();
    let entry = list_wardrobe_skins(&skins_dir)
        .map_err(to_core_err)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| to_core_err(WmlError::Config(format!("Wardrobe skin '{id}' not found."))))?;
    let png_path = skins_dir.join(&entry.file_name);
    let profile = upload_skin_file(&acc.access_token, &png_path, entry.variant)
        .await
        .map_err(to_core_err)?;
    let active_skin_data_url = wardrobe_skin_data_url(&skins_dir, &entry).ok();
    persist_avatar_cache(
        &paths,
        &acc.uuid,
        &profile,
        active_skin_data_url.as_deref(),
        false,
    );
    Ok(CoreResponse::ok(
        "auth",
        "wardrobe.apply",
        SkinProfileData {
            profile,
            active_skin_data_url,
        },
    ))
}

// ── Java, Logs & Doctor ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn java_list(
    force_refresh: Option<bool>,
    state: State<'_, GuiState>,
) -> CmdResult<JavaListPayload> {
    let force = force_refresh.unwrap_or(false);
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;

    if !force {
        if let Ok(guard) = state.java_cache.lock() {
            if let Some(cached) = guard.as_ref() {
                return Ok(CoreResponse::ok(
                    "java",
                    "list",
                    JavaListPayload {
                        default_selection: config.java.selection,
                        auto_download: config.java.auto_download,
                        runtimes: cached.clone(),
                    },
                ));
            }
        }
    }

    let runtimes = tokio::task::spawn_blocking(move || discover_all_javas(&paths))
        .await
        .map_err(|e| to_core_err(WmlError::Launch(format!("Java scan task failed: {e}"))))?;

    if let Ok(mut guard) = state.java_cache.lock() {
        *guard = Some(runtimes.clone());
    }

    Ok(CoreResponse::ok(
        "java",
        "list",
        JavaListPayload {
            default_selection: config.java.selection,
            auto_download: config.java.auto_download,
            runtimes,
        },
    ))
}

#[tauri::command]
pub async fn java_add(
    spec: String,
    app: AppHandle,
    state: State<'_, GuiState>,
) -> CmdResult<ManagedRuntimeRecord> {
    let (_, paths, resolved) = state.load_config_and_paths().map_err(to_core_err)?;
    let dl = state.downloader(&resolved).map_err(to_core_err)?;
    let sink = TauriEventSink::new(app);
    let (record, _) = run_cancellable(&state, async move {
        install_official_java_runtime(&spec, &paths, &dl, &sink).await
    })
    .await?;
    if let Ok(mut guard) = state.java_cache.lock() {
        *guard = None;
    }
    Ok(CoreResponse::ok("java", "add", record))
}

#[tauri::command]
pub async fn java_use(spec: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let _guard = state.write_lock.lock().await;
    let (cfg, _, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let updated = Config::update_key_in_file(
        &state.base_paths.config_file(),
        "java.selection",
        &spec,
        state.comment_locale(&cfg),
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("java", "use", updated.java.selection))
}

#[tauri::command]
pub async fn java_remove(spec: String, state: State<'_, GuiState>) -> CmdResult<String> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let (component, _) = remove_managed_runtime(&paths, &spec).map_err(to_core_err)?;
    if let Ok(mut guard) = state.java_cache.lock() {
        *guard = None;
    }
    Ok(CoreResponse::ok("java", "remove", component))
}

#[tauri::command]
pub async fn log_list(limit: Option<usize>, state: State<'_, GuiState>) -> CmdResult<Vec<LogEntry>> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let entries = list_logs(&paths.logs_dir, limit.unwrap_or(20)).map_err(to_core_err)?;
    Ok(CoreResponse::ok("log", "list", entries))
}

#[tauri::command]
pub async fn log_export(
    output_path: Option<String>,
    instance: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<PathBuf> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let inst = match instance.as_deref() {
        Some(q) if !q.trim().is_empty() => Some(reg.resolve(q).map_err(to_core_err)?.clone()),
        _ => None,
    };
    let game_dir = inst
        .as_ref()
        .map(|i| resolve_effective_game_dir(i, &paths, &config));
    let bundle = create_error_bundle(
        &paths.logs_dir,
        output_path.as_deref().map(Path::new),
        &BundleInput {
            instance_name: inst.as_ref().map(|i| i.name.clone()),
            minecraft_version: inst.as_ref().map(|i| i.minecraft_version.clone()),
            loader: inst.as_ref().map(|i| i.loader.to_string()),
            launcher_log: Some(state.log_session.session_log_path.clone()),
            game_dir,
            ..Default::default()
        },
    )
    .map_err(to_core_err)?;
    Ok(CoreResponse::ok("log", "export", bundle))
}

#[tauri::command]
pub async fn log_clean(keep: Option<usize>, state: State<'_, GuiState>) -> CmdResult<LogCleanReport> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let report = clean_old_logs(&paths.logs_dir, keep.unwrap_or(10)).map_err(to_core_err)?;
    Ok(CoreResponse::ok("log", "clean", report))
}

#[tauri::command]
pub async fn tools_doctor(state: State<'_, GuiState>) -> CmdResult<DoctorReport> {
    let (config, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let launcher_state = state.load_state(&paths).map_err(to_core_err)?;
    let reg = state.load_registry(&paths).map_err(to_core_err)?;
    let accounts = state.accounts.clone();
    let env_client_id = state.env.msa_client_id.clone();
    let report = tokio::task::spawn_blocking(move || {
        run_doctor(
            &paths,
            &config,
            &launcher_state,
            &accounts,
            &reg,
            env_client_id.as_deref(),
        )
    })
    .await
    .map_err(|e| to_core_err(WmlError::Config(format!("Doctor task failed: {e}"))))?;
    Ok(CoreResponse::ok("tools", "doctor", report))
}

// ── Custom Background Wallpaper (Image + Video) ──────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct BackgroundInfo {
    pub kind: String, // "default" | "image" | "video"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp"];
const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov"];

pub fn find_custom_bg_file(data_dir: &Path) -> Option<(PathBuf, bool)> {
    for ext in VIDEO_EXTS {
        let p = data_dir.join(format!("gui-background.{ext}"));
        if p.is_file() {
            return Some((p, true));
        }
    }
    for ext in IMAGE_EXTS {
        let p = data_dir.join(format!("gui-background.{ext}"));
        if p.is_file() {
            return Some((p, false));
        }
    }
    None
}

pub fn mime_for_bg(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        _ => "image/jpeg",
    }
}

fn bg_protocol_url(path: &Path, is_video: bool) -> BackgroundInfo {
    let ts = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    #[cfg(target_os = "windows")]
    let url = format!("http://wmlbg.localhost/current?v={ts}");
    #[cfg(not(target_os = "windows"))]
    let url = format!("wmlbg://localhost/current?v={ts}");

    BackgroundInfo {
        kind: if is_video { "video" } else { "image" }.to_string(),
        url: Some(url),
        file_name: fname,
    }
}

#[tauri::command]
pub async fn bg_get(state: State<'_, GuiState>) -> CmdResult<BackgroundInfo> {
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;
    let info = match find_custom_bg_file(&paths.data_dir) {
        Some((p, is_video)) => bg_protocol_url(&p, is_video),
        None => BackgroundInfo {
            kind: "default".to_string(),
            url: None,
            file_name: None,
        },
    };
    Ok(CoreResponse::ok("cfg", "bg_get", info))
}

#[tauri::command]
pub async fn bg_set(
    image_path: Option<String>,
    state: State<'_, GuiState>,
) -> CmdResult<BackgroundInfo> {
    let _guard = state.write_lock.lock().await;
    let (_, paths, _) = state.load_config_and_paths().map_err(to_core_err)?;

    for ext in IMAGE_EXTS.iter().chain(VIDEO_EXTS.iter()) {
        let old = paths.data_dir.join(format!("gui-background.{ext}"));
        if old.is_file() {
            let _ = fs::remove_file(&old);
        }
    }

    let Some(raw) = image_path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Ok(CoreResponse::ok(
            "cfg",
            "bg_set",
            BackgroundInfo {
                kind: "default".to_string(),
                url: None,
                file_name: None,
            },
        ));
    };

    let src = PathBuf::from(&raw);
    if !src.is_file() {
        return Err(to_core_err(WmlError::Config(format!(
            "Background file not found: {}",
            src.display()
        ))));
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| {
            to_core_err(WmlError::Config(
                "Unsupported file extension. Use jpg, png, webp, mp4, webm, or mov.".into(),
            ))
        })?;
    let is_video = VIDEO_EXTS.contains(&ext.as_str());
    let is_image = IMAGE_EXTS.contains(&ext.as_str());
    if !is_video && !is_image {
        return Err(to_core_err(WmlError::Config(
            "Only jpg, png, webp, mp4, webm, and mov backgrounds are supported.".into(),
        )));
    }

    let meta = fs::metadata(&src).map_err(|e| to_core_err(WmlError::io_path(&src, e)))?;
    let max_bytes: u64 = if is_video { 150 * 1024 * 1024 } else { 20 * 1024 * 1024 };
    if meta.len() > max_bytes {
        return Err(to_core_err(WmlError::Config(format!(
            "Background file exceeds size limit ({} MiB).",
            max_bytes / (1024 * 1024)
        ))));
    }

    let dest = paths.data_dir.join(format!("gui-background.{ext}"));
    fs::copy(&src, &dest).map_err(|e| to_core_err(WmlError::io_path(&dest, e)))?;
    Ok(CoreResponse::ok("cfg", "bg_set", bg_protocol_url(&dest, is_video)))
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn build_paths_info(p: &wml_core::cfg::StoragePaths) -> PathsInfo {
    PathsInfo {
        config_dir: p.config_dir.clone(),
        config_file: p.config_file(),
        data_dir: p.data_dir.clone(),
        versions_dir: p.versions_dir(),
        libraries_dir: p.libraries_dir(),
        assets_dir: p.assets_dir(),
        runtimes_dir: p.runtimes_dir(),
        skins_dir: p.skins_dir(),
        cache_dir: p.cache_dir.clone(),
        logs_dir: p.logs_dir.clone(),
        secrets_dir: p.secrets_dir.clone(),
    }
}

fn parse_loader(raw: &str) -> LoaderKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "fabric" => LoaderKind::Fabric,
        "quilt" => LoaderKind::Quilt,
        "forge" => LoaderKind::Forge,
        "neoforge" => LoaderKind::NeoForge,
        _ => LoaderKind::Vanilla,
    }
}

fn parse_pack_kind(raw: &str) -> ContentPackKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "shader" | "shaderpack" => ContentPackKind::ShaderPack,
        _ => ContentPackKind::ResourcePack,
    }
}

fn parse_nullable(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_inh_u32(key: &str, raw: &str) -> wml_core::error::Result<Option<u32>> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let v: u32 = t
        .parse()
        .map_err(|_| WmlError::Config(format!("{key} must be an integer or 'inherit', got '{t}'")))?;
    Ok(Some(v))
}

fn parse_inh_bool(key: &str, raw: &str) -> wml_core::error::Result<Option<bool>> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "inherit" | "none" => Ok(None),
        "true" | "1" | "yes" => Ok(Some(true)),
        "false" | "0" | "no" => Ok(Some(false)),
        other => Err(WmlError::Config(format!(
            "{key} must be true/false/inherit, got '{other}'"
        ))),
    }
}

fn parse_inh_args(raw: &str) -> Option<Vec<String>> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("inherit") || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.split_whitespace().map(str::to_string).collect())
    }
}

fn spawn_os_open(target: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        if target.starts_with("http://") || target.starts_with("https://") {
            std::process::Command::new("rundll32.exe")
                .args(["url.dll,FileProtocolHandler", target])
                .spawn()?;
        } else {
            std::process::Command::new("explorer.exe")
                .arg(target)
                .spawn()?;
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}
