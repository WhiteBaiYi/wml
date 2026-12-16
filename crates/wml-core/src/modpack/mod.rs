pub mod archive;
pub mod curseforge;
pub mod export;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::config::{CommentLocale, Config, LauncherState, StoragePaths};
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::events::{params_from, EventSink, EventSinkExt, StageTracker};
use crate::loader::{install_instance_with_stages, install_step_count, InstallRequest};
use crate::minecraft::{Instance, InstanceRegistry, LoaderKind};
use crate::modpack::archive::{copy_dir_recursive, extract_archive, safe_extract_path, ArchiveFormat};
use crate::modpack::curseforge::{
    default_downloads_dir, reconcile_pending_mods, resolve_curseforge_api_key,
    resolve_curseforge_modpack_files, CurseForgeFileRef, PendingModsFile, PENDING_MODS_FILE,
    PENDING_MODS_SCHEMA_VERSION,
};

pub use curseforge::{
    default_downloads_dir as user_downloads_dir, reconcile_pending_mods as sync_pending_mods,
    resolve_curseforge_api_key as get_curseforge_api_key, ManualCurseForgeMod, PendingModStatus,
    PendingModsFile as PendingModsChecklist, PendingModsReport, ResolvedCurseForgeFiles,
    PENDING_MODS_FILE as PENDING_MODS_FILENAME,
};
pub use export::{export_mrpack, MrpackExportOptions, MrpackExportReport};

#[derive(Debug, Clone, Serialize)]
pub struct ModpackInspection {
    pub archive_format: String,
    pub modpack_type: String,
    pub name: String,
    pub version: Option<String>,
    pub minecraft_version: Option<String>,
    pub loader: Option<LoaderKind>,
    pub loader_version: Option<String>,
    pub file_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModrinthIndex {
    name: String,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(default)]
    files: Vec<ModrinthFile>,
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModrinthFile {
    path: String,
    hashes: ModrinthHashes,
    #[serde(default)]
    env: Option<ModrinthEnv>,
    downloads: Vec<String>,
    #[serde(default)]
    file_size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ModrinthHashes {
    #[serde(default)]
    sha1: Option<String>,
    #[serde(default)]
    sha512: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModrinthEnv {
    #[serde(default)]
    client: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseForgeManifest {
    name: String,
    #[serde(default)]
    version: Option<String>,
    minecraft: CurseForgeMinecraft,
    #[serde(default)]
    files: Vec<CurseForgeFile>,
    #[serde(default = "default_overrides")]
    overrides: String,
}

fn default_overrides() -> String {
    "overrides".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseForgeMinecraft {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<CurseForgeModLoader>,
}

#[derive(Debug, Deserialize)]
struct CurseForgeModLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseForgeFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "default_true")]
    required: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct MultiMcPack {
    #[serde(default)]
    components: Vec<MultiMcComponent>,
}

#[derive(Debug, Deserialize)]
struct MultiMcComponent {
    uid: String,
    version: String,
}

pub struct ModpackInstallOptions<'a> {
    pub archive_path: &'a Path,
    pub instance_name: Option<&'a str>,
    pub aliases: &'a [String],
    pub into_instance: Option<&'a str>,
    pub select_after: bool,
    pub force: bool,
    pub java_override: Option<&'a str>,
    pub curseforge_api_key: Option<&'a str>,
    pub comment_locale: CommentLocale,
}

/// Inspects an archive (`.mrpack`, `.zip`, `.tar.gz`, `.7z`, etc.) without installing it.
pub fn inspect_modpack(archive_path: &Path, paths: &StoragePaths) -> Result<ModpackInspection> {
    let staging = make_staging_dir(paths, "inspect")?;
    let res = (|| -> Result<ModpackInspection> {
        let fmt = extract_archive(archive_path, &staging)?;
        let root = unwrap_single_root_dir(&staging);
        detect_inspection(&root, fmt, archive_path)
    })();
    let _ = fs::remove_dir_all(&staging);
    res
}

/// Installs a modpack archive (Modrinth `.mrpack`, CurseForge `.zip`, MultiMC/Prism, or
/// generic `.zip`/`.tar.gz`/`.7z` archive into an existing instance).
pub async fn install_modpack(
    opts: &ModpackInstallOptions<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<(Instance, Vec<String>)> {
    paths.ensure_base_dirs()?;
    if !opts.archive_path.is_file() {
        return Err(WmlError::Modpack(format!(
            "archive file '{}' does not exist",
            opts.archive_path.display()
        )));
    }

    let staging = make_staging_dir(paths, "modpack")?;
    let outcome = install_modpack_staged(
        opts, &staging, paths, config, state, registry, downloader, mirror, sink,
    )
    .await;
    let _ = fs::remove_dir_all(&staging);
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn install_modpack_staged(
    opts: &ModpackInstallOptions<'_>,
    staging: &Path,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<(Instance, Vec<String>)> {
    let has_cf_api_key =
        resolve_curseforge_api_key(config.curseforge_api_key.as_deref(), opts.curseforge_api_key)
            .is_some();
    let planned_total = peek_modpack_stage_count(opts.archive_path, has_cf_api_key).unwrap_or(2);
    let stages = StageTracker::new(planned_total);

    stages.next(sink, "extract_modpack");
    let fmt = extract_archive(opts.archive_path, staging)?;
    let root = unwrap_single_root_dir(staging);
    info!(
        archive = %opts.archive_path.display(),
        format = fmt.as_str(),
        "extracted archive to staging directory"
    );

    // 1. Modrinth modpack (`modrinth.index.json`)
    if root.join("modrinth.index.json").is_file() {
        sink.completed(
            "modpack_detected",
            params_from([
                ("kind", "modrinth".into()),
                ("format", fmt.as_str().to_string()),
            ]),
        );
        return install_modrinth(
            &root, opts, paths, config, state, registry, downloader, mirror, sink, &stages,
        )
        .await;
    }

    // 2. CurseForge modpack (`manifest.json`)
    if root.join("manifest.json").is_file() {
        sink.completed(
            "modpack_detected",
            params_from([
                ("kind", "curseforge".into()),
                ("format", fmt.as_str().to_string()),
            ]),
        );
        return install_curseforge(
            &root, opts, paths, config, state, registry, downloader, mirror, sink, &stages,
        )
        .await;
    }

    // 3. MultiMC / Prism Launcher (`mmc-pack.json`)
    if root.join("mmc-pack.json").is_file() {
        sink.completed(
            "modpack_detected",
            params_from([
                ("kind", "multimc".into()),
                ("format", fmt.as_str().to_string()),
            ]),
        );
        return install_multimc(
            &root, opts, paths, config, state, registry, downloader, mirror, sink, &stages,
        )
        .await;
    }

    // 4. Generic archive (e.g. `.zip`, `.tar.gz`, `.7z` mod bundle / config / resource archive)
    sink.completed(
        "modpack_detected",
        params_from([
            ("kind", "generic".into()),
            ("format", fmt.as_str().to_string()),
        ]),
    );
    let target_name = opts
        .into_instance
        .or(opts.instance_name)
        .or(state.selected_instance.as_deref())
        .ok_or_else(|| {
            WmlError::Modpack(
                "Archive has no modpack manifest (modrinth.index.json / manifest.json / mmc-pack.json). Specify `--into <instance>` to extract it into an existing instance."
                    .into(),
            )
        })?;

    let instance = registry.resolve(target_name)?.clone();
    let game_dir = instance.game_dir(paths, config.isolate_versions);
    stages.ensure_total(2);
    stages.next_with(
        sink,
        "apply_overrides",
        params_from([("instance", instance.name.clone())]),
    );
    let copied = copy_dir_recursive(&root, &game_dir)?;
    sink.completed(
        "overrides_applied",
        params_from([("count", copied.to_string())]),
    );
    let warnings = vec![format!(
        "Extracted {} files from generic {} archive into instance '{}'",
        copied,
        fmt.as_str(),
        instance.name
    )];
    Ok((instance, warnings))
}

#[allow(clippy::too_many_arguments)]
async fn install_modrinth(
    root: &Path,
    opts: &ModpackInstallOptions<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
) -> Result<(Instance, Vec<String>)> {
    let idx_path = root.join("modrinth.index.json");
    let raw = fs::read_to_string(&idx_path).map_err(|e| WmlError::io_path(&idx_path, e))?;
    let index: ModrinthIndex =
        serde_json::from_str(&raw).map_err(|e| WmlError::json("parsing modrinth.index.json", e))?;

    let mc_version = index
        .dependencies
        .get("minecraft")
        .cloned()
        .ok_or_else(|| WmlError::Modpack("modrinth.index.json is missing 'minecraft' dependency".into()))?;

    let (loader, loader_ver) = resolve_modrinth_loader(&index.dependencies);
    stages.ensure_total(1 + install_step_count(loader) + 2);
    let target_name = opts
        .instance_name
        .map(str::to_string)
        .unwrap_or_else(|| sanitize_name(&index.name));

    let instance = install_instance_with_stages(
        &InstallRequest {
            mc_version: &mc_version,
            instance_name: Some(&target_name),
            aliases: opts.aliases,
            loader,
            loader_version: loader_ver.as_deref(),
            isolated: true,
            java_override: opts.java_override,
            select_after: opts.select_after,
            force: opts.force,
            comment_locale: opts.comment_locale,
        },
        paths,
        config,
        state,
        registry,
        downloader,
        mirror,
        sink,
        stages,
    )
    .await?;

    let game_dir = instance.instance_dir(paths);

    // Download all client-compatible modpack files with hash verification.
    let mut tasks = Vec::new();
    for f in &index.files {
        if let Some(env) = &f.env {
            if env.client.as_deref() == Some("unsupported") {
                continue;
            }
        }
        if f.downloads.is_empty() {
            continue;
        }
        let dest = safe_extract_path(&game_dir, &f.path)?;
        let checksum = f
            .hashes
            .sha512
            .clone()
            .map(Checksum::Sha512)
            .or_else(|| f.hashes.sha1.clone().map(Checksum::Sha1));
        tasks.push(DownloadTask {
            urls: f.downloads.clone(),
            dest,
            checksum,
            label: f.path.clone(),
            expected_size: f.file_size.filter(|&s| s > 0),
        });
    }

    stages.next_with(
        sink,
        "download_modpack_files",
        params_from([("count", tasks.len().to_string())]),
    );
    info!(count = tasks.len(), pack = %index.name, "downloading Modrinth modpack files");
    let _stats = downloader
        .download_many("download_modpack_files", tasks, sink)
        .await?;

    // Apply overrides and client-overrides.
    stages.next(sink, "apply_overrides");
    let c1 = copy_dir_recursive(&root.join("overrides"), &game_dir)?;
    let c2 = copy_dir_recursive(&root.join("client-overrides"), &game_dir)?;
    sink.completed(
        "overrides_applied",
        params_from([("count", (c1 + c2).to_string())]),
    );

    Ok((instance, Vec::new()))
}

#[allow(clippy::too_many_arguments)]
async fn install_curseforge(
    root: &Path,
    opts: &ModpackInstallOptions<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
) -> Result<(Instance, Vec<String>)> {
    let manifest_path = root.join("manifest.json");
    let raw =
        fs::read_to_string(&manifest_path).map_err(|e| WmlError::io_path(&manifest_path, e))?;
    let manifest: CurseForgeManifest = serde_json::from_str(&raw)
        .map_err(|e| WmlError::json("parsing CurseForge manifest.json", e))?;

    let (loader, loader_ver) = resolve_curseforge_loader(&manifest.minecraft.mod_loaders);
    let required_refs: Vec<CurseForgeFileRef> = manifest
        .files
        .iter()
        .filter(|f| f.required)
        .map(|f| CurseForgeFileRef {
            project_id: f.project_id,
            file_id: f.file_id,
        })
        .collect();
    let cf_api_key =
        resolve_curseforge_api_key(config.curseforge_api_key.as_deref(), opts.curseforge_api_key);
    let will_download_cf = cf_api_key.is_some() && !required_refs.is_empty();
    let extra_steps = if will_download_cf { 2 } else { 1 };
    stages.ensure_total(1 + install_step_count(loader) + extra_steps);

    let target_name = opts
        .instance_name
        .map(str::to_string)
        .unwrap_or_else(|| sanitize_name(&manifest.name));

    let instance = install_instance_with_stages(
        &InstallRequest {
            mc_version: &manifest.minecraft.version,
            instance_name: Some(&target_name),
            aliases: opts.aliases,
            loader,
            loader_version: loader_ver.as_deref(),
            isolated: true,
            java_override: opts.java_override,
            select_after: opts.select_after,
            force: opts.force,
            comment_locale: opts.comment_locale,
        },
        paths,
        config,
        state,
        registry,
        downloader,
        mirror,
        sink,
        stages,
    )
    .await?;

    let game_dir = instance.instance_dir(paths);
    let warnings = Vec::new();

    if let Some(api_key) = cf_api_key.filter(|_| !required_refs.is_empty()) {
        stages.next_with(
            sink,
            "download_modpack_files",
            params_from([("count", required_refs.len().to_string())]),
        );
        info!(
            count = required_refs.len(),
            pack = %manifest.name,
            "resolving CurseForge modpack files via CurseForge Core API v1"
        );
        let resolved =
            resolve_curseforge_modpack_files(&required_refs, &game_dir, &api_key, downloader)
                .await?;
        if resolved.resolved_via_modrinth > 0 {
            sink.completed(
                "curseforge_modrinth_fallback",
                params_from([("count", resolved.resolved_via_modrinth.to_string())]),
            );
        }
        if !resolved.tasks.is_empty() {
            let _stats = downloader
                .download_many("download_modpack_files", resolved.tasks, sink)
                .await?;
        }

        let pending_path = instance.instance_dir(paths).join(PENDING_MODS_FILE);
        if !resolved.manual_downloads.is_empty() {
            let scan_dirs: Vec<PathBuf> = default_downloads_dir().into_iter().collect();
            let (report, remaining) =
                reconcile_pending_mods(&resolved.manual_downloads, &game_dir, &scan_dirs)?;
            if report.newly_imported > 0 {
                sink.completed(
                    "pending_mods_imported",
                    params_from([("count", report.newly_imported.to_string())]),
                );
            }
            PendingModsFile {
                schema_version: PENDING_MODS_SCHEMA_VERSION,
                modpack_name: Some(manifest.name.clone()),
                items: remaining.clone(),
            }
            .save_or_remove(&pending_path)?;

            if !remaining.is_empty() {
                warn!(
                    count = remaining.len(),
                    "some CurseForge mods prohibit third-party distribution and await manual download"
                );
                sink.notice_warn(
                    "curseforge_restricted_mods",
                    params_from([
                        ("count", remaining.len().to_string()),
                        ("mods_dir", game_dir.join("mods").display().to_string()),
                    ]),
                );
            }
        } else {
            PendingModsFile::default().save_or_remove(&pending_path)?;
        }
    } else if !required_refs.is_empty() {
        warn!(
            count = required_refs.len(),
            "CurseForge API key is required for automated mod file resolution"
        );
        sink.notice_warn(
            "curseforge_manual_mods",
            params_from([
                ("count", required_refs.len().to_string()),
                ("mods_dir", game_dir.join("mods").display().to_string()),
            ]),
        );
    }

    stages.next(sink, "apply_overrides");
    let copied = copy_dir_recursive(&root.join(&manifest.overrides), &game_dir)?;
    sink.completed(
        "overrides_applied",
        params_from([("count", copied.to_string())]),
    );

    Ok((instance, warnings))
}

#[allow(clippy::too_many_arguments)]
async fn install_multimc(
    root: &Path,
    opts: &ModpackInstallOptions<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
) -> Result<(Instance, Vec<String>)> {
    let pack_path = root.join("mmc-pack.json");
    let raw = fs::read_to_string(&pack_path).map_err(|e| WmlError::io_path(&pack_path, e))?;
    let pack: MultiMcPack =
        serde_json::from_str(&raw).map_err(|e| WmlError::json("parsing mmc-pack.json", e))?;

    let mut mc_version = None;
    let mut loader = LoaderKind::Vanilla;
    let mut loader_ver = None;

    for comp in &pack.components {
        match comp.uid.as_str() {
            "net.minecraft" => mc_version = Some(comp.version.clone()),
            "net.fabricmc.fabric-loader" => {
                loader = LoaderKind::Fabric;
                loader_ver = Some(comp.version.clone());
            }
            "org.quiltmc.quilt-loader" => {
                loader = LoaderKind::Quilt;
                loader_ver = Some(comp.version.clone());
            }
            "net.minecraftforge" => {
                loader = LoaderKind::Forge;
                loader_ver = Some(comp.version.clone());
            }
            "net.neoforged" => {
                loader = LoaderKind::NeoForge;
                loader_ver = Some(comp.version.clone());
            }
            _ => {}
        }
    }

    let mc_version = mc_version
        .ok_or_else(|| WmlError::Modpack("mmc-pack.json does not specify 'net.minecraft'".into()))?;
    stages.ensure_total(1 + install_step_count(loader) + 1);
    let fallback_name = opts
        .archive_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("multimc-{mc_version}"));
    let target_name = opts
        .instance_name
        .map(str::to_string)
        .unwrap_or_else(|| sanitize_name(&fallback_name));

    let instance = install_instance_with_stages(
        &InstallRequest {
            mc_version: &mc_version,
            instance_name: Some(&target_name),
            aliases: opts.aliases,
            loader,
            loader_version: loader_ver.as_deref(),
            isolated: true,
            java_override: opts.java_override,
            select_after: opts.select_after,
            force: opts.force,
            comment_locale: opts.comment_locale,
        },
        paths,
        config,
        state,
        registry,
        downloader,
        mirror,
        sink,
        stages,
    )
    .await?;

    let game_dir = instance.instance_dir(paths);
    stages.next(sink, "apply_overrides");
    let copied = if root.join(".minecraft").is_dir() {
        copy_dir_recursive(&root.join(".minecraft"), &game_dir)?
    } else if root.join("minecraft").is_dir() {
        copy_dir_recursive(&root.join("minecraft"), &game_dir)?
    } else {
        0
    };
    sink.completed(
        "overrides_applied",
        params_from([("count", copied.to_string())]),
    );

    Ok((instance, Vec::new()))
}

fn detect_inspection(
    root: &Path,
    fmt: ArchiveFormat,
    archive_path: &Path,
) -> Result<ModpackInspection> {
    if root.join("modrinth.index.json").is_file() {
        let raw = fs::read_to_string(root.join("modrinth.index.json"))?;
        let idx: ModrinthIndex =
            serde_json::from_str(&raw).map_err(|e| WmlError::json("modrinth.index.json", e))?;
        let (loader, loader_ver) = resolve_modrinth_loader(&idx.dependencies);
        return Ok(ModpackInspection {
            archive_format: fmt.as_str().to_string(),
            modpack_type: "modrinth".to_string(),
            name: idx.name,
            version: idx.version_id,
            minecraft_version: idx.dependencies.get("minecraft").cloned(),
            loader: Some(loader),
            loader_version: loader_ver,
            file_count: idx.files.len(),
        });
    }

    if root.join("manifest.json").is_file() {
        let raw = fs::read_to_string(root.join("manifest.json"))?;
        let m: CurseForgeManifest =
            serde_json::from_str(&raw).map_err(|e| WmlError::json("manifest.json", e))?;
        let (loader, loader_ver) = resolve_curseforge_loader(&m.minecraft.mod_loaders);
        return Ok(ModpackInspection {
            archive_format: fmt.as_str().to_string(),
            modpack_type: "curseforge".to_string(),
            name: m.name,
            version: m.version,
            minecraft_version: Some(m.minecraft.version),
            loader: Some(loader),
            loader_version: loader_ver,
            file_count: m.files.len(),
        });
    }

    if root.join("mmc-pack.json").is_file() {
        let raw = fs::read_to_string(root.join("mmc-pack.json"))?;
        let pack: MultiMcPack =
            serde_json::from_str(&raw).map_err(|e| WmlError::json("mmc-pack.json", e))?;
        let mc_ver = pack
            .components
            .iter()
            .find(|c| c.uid == "net.minecraft")
            .map(|c| c.version.clone());
        return Ok(ModpackInspection {
            archive_format: fmt.as_str().to_string(),
            modpack_type: "multimc".to_string(),
            name: archive_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "multimc-pack".into()),
            version: None,
            minecraft_version: mc_ver,
            loader: None,
            loader_version: None,
            file_count: pack.components.len(),
        });
    }

    Ok(ModpackInspection {
        archive_format: fmt.as_str().to_string(),
        modpack_type: "generic".to_string(),
        name: archive_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archive".into()),
        version: None,
        minecraft_version: None,
        loader: None,
        loader_version: None,
        file_count: 0,
    })
}

fn resolve_modrinth_loader(deps: &HashMap<String, String>) -> (LoaderKind, Option<String>) {
    if let Some(v) = deps.get("neoforge").or_else(|| deps.get("neoforge-loader")) {
        return (LoaderKind::NeoForge, Some(v.clone()));
    }
    if let Some(v) = deps.get("forge").or_else(|| deps.get("forge-loader")) {
        return (LoaderKind::Forge, Some(v.clone()));
    }
    if let Some(v) = deps.get("fabric-loader") {
        return (LoaderKind::Fabric, Some(v.clone()));
    }
    if let Some(v) = deps.get("quilt-loader") {
        return (LoaderKind::Quilt, Some(v.clone()));
    }
    (LoaderKind::Vanilla, None)
}

fn resolve_curseforge_loader(loaders: &[CurseForgeModLoader]) -> (LoaderKind, Option<String>) {
    let chosen = loaders
        .iter()
        .find(|l| l.primary)
        .or_else(|| loaders.first());
    let Some(entry) = chosen else {
        return (LoaderKind::Vanilla, None);
    };
    let id = entry.id.trim();
    if let Some(v) = id.strip_prefix("neoforge-") {
        (LoaderKind::NeoForge, Some(v.to_string()))
    } else if let Some(v) = id.strip_prefix("forge-") {
        (LoaderKind::Forge, Some(v.to_string()))
    } else if let Some(v) = id.strip_prefix("fabric-") {
        (LoaderKind::Fabric, Some(v.to_string()))
    } else if let Some(v) = id.strip_prefix("quilt-") {
        (LoaderKind::Quilt, Some(v.to_string()))
    } else {
        (LoaderKind::Vanilla, None)
    }
}

fn make_staging_dir(paths: &StoragePaths, prefix: &str) -> Result<PathBuf> {
    let stamp = chrono::Utc::now().timestamp_millis();
    let dir = paths
        .cache_dir
        .join("staging")
        .join(format!("{prefix}-{stamp}-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| WmlError::io_path(&dir, e))?;
    Ok(dir)
}

fn unwrap_single_root_dir(dir: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    if entries.len() == 1 && entries[0].is_dir() {
        let candidate = &entries[0];
        let wraps_manifest = candidate.join("modrinth.index.json").is_file()
            || candidate.join("manifest.json").is_file()
            || candidate.join("mmc-pack.json").is_file();
        if wraps_manifest {
            return candidate.clone();
        }
    }
    dir.to_path_buf()
}

/// Peeks inside a `.mrpack` or `.zip` archive in memory to compute the exact top-level stage count
/// before step 1 is emitted, ensuring `[1/N] .. [N/N]` is accurate and strictly monotonic from the start.
fn peek_modpack_stage_count(archive_path: &Path, has_cf_api_key: bool) -> Option<usize> {
    use std::io::Read as _;
    let file = fs::File::open(archive_path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).ok()?;
        let name = entry.name().trim_start_matches("./");
        let file_name = Path::new(name).file_name()?.to_str()?;
        let depth = Path::new(name).components().count();
        if depth > 2 {
            continue;
        }
        if file_name == "modrinth.index.json" {
            let mut raw = String::new();
            entry.read_to_string(&mut raw).ok()?;
            let idx: ModrinthIndex = serde_json::from_str(&raw).ok()?;
            let (loader, _) = resolve_modrinth_loader(&idx.dependencies);
            return Some(1 + install_step_count(loader) + 2);
        }
        if file_name == "manifest.json" {
            let mut raw = String::new();
            entry.read_to_string(&mut raw).ok()?;
            let m: CurseForgeManifest = serde_json::from_str(&raw).ok()?;
            let (loader, _) = resolve_curseforge_loader(&m.minecraft.mod_loaders);
            let has_required = m.files.iter().any(|f| f.required);
            let extra = if has_cf_api_key && has_required { 2 } else { 1 };
            return Some(1 + install_step_count(loader) + extra);
        }
        if file_name == "mmc-pack.json" {
            let mut raw = String::new();
            entry.read_to_string(&mut raw).ok()?;
            let pack: MultiMcPack = serde_json::from_str(&raw).ok()?;
            let mut loader = LoaderKind::Vanilla;
            for comp in &pack.components {
                match comp.uid.as_str() {
                    "net.fabricmc.fabric-loader" => loader = LoaderKind::Fabric,
                    "org.quiltmc.quilt-loader" => loader = LoaderKind::Quilt,
                    "net.minecraftforge" => loader = LoaderKind::Forge,
                    "net.neoforged" => loader = LoaderKind::NeoForge,
                    _ => {}
                }
            }
            return Some(1 + install_step_count(loader) + 1);
        }
    }
    None
}

fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            other => other,
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "modpack-instance".to_string()
    } else {
        cleaned
    }
}
