pub mod fabric;
pub mod forgelike;

use std::fs;

use chrono::Utc;
use tracing::{info, warn};

use crate::config::{
    CommentLocale, Config, InstanceConfig, JavaPreference, LauncherState, StoragePaths,
};
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::events::{
    format_bytes, format_speed, params_from, EventSink, EventSinkExt, StageTracker,
};
use crate::loader::fabric::{fetch_fabric_like_profile, list_fabric_like_versions};
use crate::loader::forgelike::{install_forgelike, list_forge_versions, list_neoforge_versions};
use crate::minecraft::{
    ensure_version_files_with_stages, fetch_vanilla_metadata, validate_instance_name, InstallState,
    Instance, InstanceRegistry, LoaderKind, VersionMetadata,
};

pub use fabric::LoaderVersionSummary;

pub struct InstallRequest<'a> {
    pub mc_version: &'a str,
    pub instance_name: Option<&'a str>,
    pub aliases: &'a [String],
    pub loader: LoaderKind,
    pub loader_version: Option<&'a str>,
    pub isolated: bool,
    pub java_override: Option<&'a str>,
    pub select_after: bool,
    pub force: bool,
    pub comment_locale: CommentLocale,
}

/// Lists available loader versions for a specific Minecraft version.
pub async fn list_loader_versions(
    loader: LoaderKind,
    mc_version: &str,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<Vec<LoaderVersionSummary>> {
    match loader {
        LoaderKind::Vanilla => Ok(vec![LoaderVersionSummary {
            version: mc_version.to_string(),
            stable: true,
        }]),
        LoaderKind::Fabric | LoaderKind::Quilt => {
            list_fabric_like_versions(loader, mc_version, downloader, mirror).await
        }
        LoaderKind::Forge => list_forge_versions(mc_version, downloader, mirror).await,
        LoaderKind::NeoForge => list_neoforge_versions(mc_version, downloader, mirror).await,
    }
}

/// Full end-to-end installation of a Vanilla or modded (Fabric / Quilt / Forge / NeoForge) instance
/// using write-ahead instance registration so interrupted or failed installs are always tracked
/// in `instances.json` and can be resumed or cleanly removed with `wml rm`.
pub async fn install_instance(
    req: &InstallRequest<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<Instance> {
    let stages = StageTracker::new(install_step_count(req.loader));
    install_instance_with_stages(
        req, paths, config, state, registry, downloader, mirror, sink, &stages,
    )
    .await
}

/// Same as [`install_instance`], advancing a shared [`StageTracker`] so parent workflows (such as
/// modpack installation) keep strictly monotonic `[step/total]` numbering.
#[allow(clippy::too_many_arguments)]
pub async fn install_instance_with_stages(
    req: &InstallRequest<'_>,
    paths: &StoragePaths,
    config: &Config,
    state: &mut LauncherState,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
) -> Result<Instance> {
    paths.ensure_base_dirs()?;

    for alias in req.aliases {
        crate::minecraft::instance::validate_alias(alias)?;
    }

    // Step: Fetch vanilla manifest & version metadata
    stages.next_with(
        sink,
        "fetch_manifest",
        params_from([("version", req.mc_version.to_string())]),
    );
    let (resolved_mc_version, vanilla_meta) =
        fetch_vanilla_metadata(req.mc_version, downloader, mirror).await?;

    let default_name = match req.loader {
        LoaderKind::Vanilla => resolved_mc_version.clone(),
        other => format!("{other}-{resolved_mc_version}"),
    };
    let instance_name = req
        .instance_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_name);

    validate_instance_name(&instance_name)?;

    // Allow resuming incomplete (`Installing` / `Failed`) instances without `--force`,
    // while protecting completed (`Ready`) instances unless `--force` is passed.
    let resuming_incomplete = if let Some(existing) = registry.instances.get(&instance_name) {
        if existing.state == InstallState::Ready && !req.force {
            return Err(WmlError::InstanceAlreadyExists {
                name: instance_name,
            });
        }
        existing.state != InstallState::Ready
    } else {
        false
    };

    // Write-ahead registration: persist the instance entry in `instances.json` with
    // `state = Installing` BEFORE creating `versions/<name>/` or downloading any files.
    // Even if the user presses Ctrl+C or the process crashes mid-install, `wml ls` and
    // `wml rm <id|name|alias>` can immediately see and cleanly remove the directory.
    let preserved_aliases = registry
        .instances
        .get(&instance_name)
        .map(|old| old.aliases.clone())
        .unwrap_or_default();

    let java_pref_str = req
        .java_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let java_path_compat = java_pref_str.as_deref().and_then(|s| match JavaPreference::parse(s) {
        JavaPreference::Path(p) => Some(p),
        _ => None,
    });

    let registered = registry.upsert(Instance {
        id: 0,
        name: instance_name.clone(),
        aliases: preserved_aliases,
        state: InstallState::Installing,
        minecraft_version: resolved_mc_version.clone(),
        loader: req.loader,
        loader_version: req.loader_version.map(str::to_string),
        version_id: resolved_mc_version.clone(),
        isolated: req.isolated,
        created_at: Utc::now(),
        last_played: None,
        java: java_pref_str,
        java_path: java_path_compat,
        max_memory_mb: None,
    });
    for alias in req.aliases {
        registry.add_alias(&registered.name, alias)?;
    }
    let pre_instance = registry.get(&registered.name)?.clone();
    registry.save(&paths.instances_file())?;

    sink.completed(
        if resuming_incomplete {
            "instance_resumed"
        } else {
            "instance_preregistered"
        },
        params_from([
            ("version", resolved_mc_version.clone()),
            ("java_major", vanilla_meta.required_java_major().to_string()),
            ("instance", pre_instance.name.clone()),
            ("id", pre_instance.id.to_string()),
        ]),
    );

    // Execute the filesystem & network installation stages. If anything fails, mark the
    // pre-registered instance as `Failed` in `instances.json` so it remains tracked and removable.
    let outcome = execute_install_stages(
        req,
        &instance_name,
        &resolved_mc_version,
        vanilla_meta,
        paths,
        config,
        downloader,
        mirror,
        sink,
        stages,
    )
    .await;

    let (resolved_loader_ver, final_meta) = match outcome {
        Ok(res) => res,
        Err(err) => {
            if let Ok(entry) = registry.get_mut(&instance_name) {
                entry.state = InstallState::Failed;
                if let Err(save_err) = registry.save(&paths.instances_file()) {
                    warn!(error = %save_err, "failed to persist Failed state for instance");
                }
            }
            return Err(err);
        }
    };

    // Final Step: Mark instance Ready, generate `instance.toml` from global `[java]` template, and persist metadata
    stages.next(sink, "finalize_instance");
    if let Ok(entry) = registry.get_mut(&instance_name) {
        entry.state = InstallState::Ready;
        entry.loader_version = resolved_loader_ver;
        entry.version_id = final_meta.id.clone();
    }
    let instance = registry.get(&instance_name)?.clone();
    let inst_cfg_path = instance.instance_config_path(paths);
    if !inst_cfg_path.exists() {
        let inst_cfg =
            InstanceConfig::from_global_template(config, req.java_override, req.isolated);
        inst_cfg.save_with_comments(&inst_cfg_path, req.comment_locale)?;
    }
    registry.save(&paths.instances_file())?;

    let selected = if req.select_after || state.selected_instance.is_none() {
        state.selected_instance = Some(instance.name.clone());
        state.save(&paths.state_file())?;
        true
    } else {
        false
    };
    sink.finished(
        if selected {
            "instance_saved_default"
        } else {
            "instance_saved"
        },
        params_from([
            ("instance", instance.name.clone()),
            ("id", instance.id.to_string()),
        ]),
    );

    info!(id = instance.id, instance = %instance.name, loader = %instance.loader, "installation complete");
    Ok(instance)
}

#[allow(clippy::too_many_arguments)]
async fn execute_install_stages(
    req: &InstallRequest<'_>,
    instance_name: &str,
    resolved_mc_version: &str,
    vanilla_meta: VersionMetadata,
    paths: &StoragePaths,
    config: &Config,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
) -> Result<(Option<String>, VersionMetadata)> {
    let inst_dir = paths.version_dir(instance_name);
    fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;

    // Step: Download vanilla client JAR (needed early for Forge/NeoForge processors)
    stages.next(sink, "download_client_jar");
    let client_jar = inst_dir.join(format!("{resolved_mc_version}.jar"));
    if let Some(client_dl) = vanilla_meta
        .downloads
        .as_ref()
        .and_then(|d| d.client.as_ref())
    {
        let primary = mirror.rewrite_mojang_url(&client_dl.url);
        let mut urls = vec![primary.clone()];
        if primary != client_dl.url {
            urls.push(client_dl.url.clone());
        }
        let label = format!("client-{resolved_mc_version}.jar");
        let stats = downloader
            .download_file_with_progress(
                &DownloadTask {
                    urls,
                    dest: client_jar.clone(),
                    checksum: client_dl.sha1.clone().map(Checksum::Sha1),
                    label: label.clone(),
                    expected_size: client_dl.size,
                },
                sink,
            )
            .await?;
        sink.completed(
            if stats.downloaded {
                "file_downloaded"
            } else {
                "file_cached"
            },
            params_from([
                ("file", label),
                ("bytes", format_bytes(stats.bytes)),
                ("speed", format_speed(stats.bytes, stats.elapsed)),
            ]),
        );
    }

    // Optional Step: Install Mod Loader
    let (resolved_loader_ver, final_meta) = match req.loader {
        LoaderKind::Vanilla => (None, vanilla_meta),
        LoaderKind::Fabric | LoaderKind::Quilt => {
            stages.next_with(
                sink,
                "install_loader",
                params_from([("loader", req.loader.to_string())]),
            );
            let (ver, child_meta) = fetch_fabric_like_profile(
                req.loader,
                resolved_mc_version,
                req.loader_version,
                downloader,
                mirror,
            )
            .await?;
            sink.completed(
                "loader_profile_resolved",
                params_from([
                    ("loader", req.loader.to_string()),
                    ("version", ver.clone()),
                    ("libraries", child_meta.libraries.len().to_string()),
                ]),
            );
            let merged = vanilla_meta.merge_child(&child_meta);
            (Some(ver), merged)
        }
        LoaderKind::Forge | LoaderKind::NeoForge => {
            stages.next_with(
                sink,
                "install_loader",
                params_from([("loader", req.loader.to_string())]),
            );
            let java_pref = req
                .java_override
                .map(JavaPreference::parse)
                .filter(|p| !p.is_auto())
                .unwrap_or_else(|| JavaPreference::parse(&config.java.selection));
            let req_component = vanilla_meta
                .java_version
                .as_ref()
                .map(|j| j.component.as_str())
                .filter(|s| !s.trim().is_empty());
            let (ver, child_meta) = install_forgelike(
                req.loader,
                resolved_mc_version,
                req.loader_version,
                &client_jar,
                vanilla_meta.required_java_major(),
                req_component,
                &java_pref,
                config.java.auto_download,
                paths,
                downloader,
                mirror,
                sink,
            )
            .await?;
            let merged = vanilla_meta.merge_child(&child_meta);
            (Some(ver), merged)
        }
    };

    let game_dir = if req.isolated && config.isolate_versions {
        inst_dir.clone()
    } else {
        paths.data_dir.clone()
    };

    // Steps for libraries, natives extraction, and game assets
    ensure_version_files_with_stages(
        &final_meta,
        resolved_mc_version,
        instance_name,
        paths,
        &game_dir,
        downloader,
        mirror,
        sink,
        stages,
    )
    .await?;

    Ok((resolved_loader_ver, final_meta))
}

/// Returns the exact number of segmented steps `install_instance` performs for a given loader.
pub fn install_step_count(loader: LoaderKind) -> usize {
    match loader {
        LoaderKind::Vanilla => 6,
        _ => 7,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LoaderUpgradeCheck {
    pub instance: String,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    pub current_version: Option<String>,
    pub target_version: String,
    pub target_stable: bool,
    pub up_to_date: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LoaderUpgradeOutcome {
    pub instance: String,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    pub previous_version: Option<String>,
    pub new_version: String,
    pub version_id: String,
    pub changed: bool,
}

/// Checks whether a newer loader version is available for a modded instance without mutating files.
pub async fn check_loader_upgrade(
    instance: &Instance,
    requested_version: Option<&str>,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<LoaderUpgradeCheck> {
    if instance.loader == LoaderKind::Vanilla {
        return Err(WmlError::Config(format!(
            "Instance '{}' is vanilla and has no mod loader to upgrade.",
            instance.name
        )));
    }

    let available =
        list_loader_versions(instance.loader, &instance.minecraft_version, downloader, mirror)
            .await?;
    if available.is_empty() {
        return Err(WmlError::Loader {
            loader: instance.loader.to_string(),
            message: format!(
                "No {} versions available for Minecraft {}",
                instance.loader, instance.minecraft_version
            ),
        });
    }

    let (target_version, target_stable) = if let Some(req) = requested_version {
        let trimmed = req.trim();
        let found = available.iter().find(|v| v.version == trimmed);
        (trimmed.to_string(), found.map(|v| v.stable).unwrap_or(false))
    } else {
        let best = available
            .iter()
            .find(|v| v.stable)
            .unwrap_or(&available[0]);
        (best.version.clone(), best.stable)
    };

    let up_to_date = instance.loader_version.as_deref() == Some(target_version.as_str());
    Ok(LoaderUpgradeCheck {
        instance: instance.name.clone(),
        minecraft_version: instance.minecraft_version.clone(),
        loader: instance.loader,
        current_version: instance.loader_version.clone(),
        target_version,
        target_stable,
        up_to_date,
    })
}

/// Upgrades a modded instance's loader version safely:
/// backs up `version.json`, downloads missing libraries, rebuilds `version.json`,
/// atomically updates `instances.json`, and rolls back `version.json` on any failure.
#[allow(clippy::too_many_arguments)]
pub async fn upgrade_instance_loader(
    instance_name: &str,
    requested_version: Option<&str>,
    paths: &StoragePaths,
    config: &Config,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<LoaderUpgradeOutcome> {
    let instance = registry.get(instance_name)?.clone();
    let check = check_loader_upgrade(&instance, requested_version, downloader, mirror).await?;

    if check.up_to_date {
        return Ok(LoaderUpgradeOutcome {
            instance: instance.name.clone(),
            minecraft_version: instance.minecraft_version.clone(),
            loader: instance.loader,
            previous_version: instance.loader_version.clone(),
            new_version: check.target_version,
            version_id: instance.version_id.clone(),
            changed: false,
        });
    }

    let version_json_path = instance.version_json_path(paths);
    let backup_path = instance.instance_dir(paths).join("version.json.bak");
    let backup_bytes = backup_version_json(&version_json_path, &backup_path)?;

    let stages = StageTracker::new(5);
    let upgrade_res: Result<(String, VersionMetadata)> = async {
        stages.next(sink, "fetch_manifest");
        let (resolved_mc, vanilla_meta) =
            fetch_vanilla_metadata(&instance.minecraft_version, downloader, mirror).await?;
        let inst_dir = instance.instance_dir(paths);
        fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;
        let client_jar = inst_dir.join(format!("{resolved_mc}.jar"));
        if let Some(client_dl) = vanilla_meta
            .downloads
            .as_ref()
            .and_then(|d| d.client.as_ref())
        {
            let primary = mirror.rewrite_mojang_url(&client_dl.url);
            let mut urls = vec![primary.clone()];
            if primary != client_dl.url {
                urls.push(client_dl.url.clone());
            }
            downloader
                .download_file(&DownloadTask {
                    urls,
                    dest: client_jar.clone(),
                    checksum: client_dl.sha1.clone().map(Checksum::Sha1),
                    label: format!("client-{resolved_mc}.jar"),
                    expected_size: client_dl.size,
                })
                .await?;
        }

        stages.next_with(
            sink,
            "upgrade_loader",
            params_from([
                ("loader", instance.loader.to_string()),
                ("version", check.target_version.clone()),
            ]),
        );
        let (resolved_ver, final_meta) = match instance.loader {
            LoaderKind::Fabric | LoaderKind::Quilt => {
                let (ver, child_meta) = fetch_fabric_like_profile(
                    instance.loader,
                    &resolved_mc,
                    Some(&check.target_version),
                    downloader,
                    mirror,
                )
                .await?;
                (ver, vanilla_meta.merge_child(&child_meta))
            }
            LoaderKind::Forge | LoaderKind::NeoForge => {
                let inst_cfg =
                    InstanceConfig::load_if_exists(&instance.instance_config_path(paths))?;
                let java_pref = inst_cfg
                    .as_ref()
                    .map(|c| JavaPreference::parse(&c.java.selection))
                    .filter(|p| !p.is_auto())
                    .unwrap_or_else(|| JavaPreference::parse(&config.java.selection));
                let req_component = vanilla_meta
                    .java_version
                    .as_ref()
                    .map(|j| j.component.as_str())
                    .filter(|s| !s.trim().is_empty());
                let (ver, child_meta) = install_forgelike(
                    instance.loader,
                    &resolved_mc,
                    Some(&check.target_version),
                    &client_jar,
                    vanilla_meta.required_java_major(),
                    req_component,
                    &java_pref,
                    config.java.auto_download,
                    paths,
                    downloader,
                    mirror,
                    sink,
                )
                .await?;
                (ver, vanilla_meta.merge_child(&child_meta))
            }
            LoaderKind::Vanilla => unreachable!("vanilla rejected earlier"),
        };

        let game_dir = instance.game_dir(paths, config.isolate_versions);
        ensure_version_files_with_stages(
            &final_meta,
            &resolved_mc,
            &instance.name,
            paths,
            &game_dir,
            downloader,
            mirror,
            sink,
            &stages,
        )
        .await?;

        Ok((resolved_ver, final_meta))
    }
    .await;

    match upgrade_res {
        Ok((resolved_ver, final_meta)) => {
            let _ = fs::remove_file(&backup_path);
            let prev = instance.loader_version.clone();
            if let Ok(entry) = registry.get_mut(&instance.name) {
                entry.loader_version = Some(resolved_ver.clone());
                entry.version_id = final_meta.id.clone();
            }
            registry.save(&paths.instances_file())?;
            Ok(LoaderUpgradeOutcome {
                instance: instance.name,
                minecraft_version: instance.minecraft_version,
                loader: instance.loader,
                previous_version: prev,
                new_version: resolved_ver,
                version_id: final_meta.id,
                changed: true,
            })
        }
        Err(err) => {
            restore_version_json_backup(&version_json_path, &backup_path, backup_bytes.as_deref());
            Err(err)
        }
    }
}

/// Backs up an existing `version.json` to `version.json.bak` and returns its original bytes.
pub fn backup_version_json(
    version_json_path: &std::path::Path,
    backup_path: &std::path::Path,
) -> Result<Option<Vec<u8>>> {
    if !version_json_path.is_file() {
        return Ok(None);
    }
    let bytes =
        fs::read(version_json_path).map_err(|e| WmlError::io_path(version_json_path, e))?;
    crate::config::atomic_write_bytes(backup_path, &bytes)?;
    Ok(Some(bytes))
}

/// Restores `version.json` from its in-memory/file backup after a failed upgrade attempt.
pub fn restore_version_json_backup(
    version_json_path: &std::path::Path,
    backup_path: &std::path::Path,
    backup_bytes: Option<&[u8]>,
) {
    if let Some(bytes) = backup_bytes {
        let _ = crate::config::atomic_write_bytes(version_json_path, bytes);
    } else if backup_path.is_file() {
        if let Ok(bytes) = fs::read(backup_path) {
            let _ = crate::config::atomic_write_bytes(version_json_path, &bytes);
        }
    }
    let _ = fs::remove_file(backup_path);
}

/// Runs an upgrade transaction against `version.json` with automatic rollback if `op` fails.
pub fn run_version_json_transaction<F, T>(
    version_json_path: &std::path::Path,
    backup_path: &std::path::Path,
    op: F,
) -> Result<T>
where
    F: FnOnce() -> Result<T>,
{
    let backup = backup_version_json(version_json_path, backup_path)?;
    match op() {
        Ok(val) => {
            let _ = fs::remove_file(backup_path);
            Ok(val)
        }
        Err(err) => {
            restore_version_json_backup(version_json_path, backup_path, backup.as_deref());
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_json_upgrade_rolls_back_on_failure_and_cleans_backup_on_success() {
        let tmp = tempfile::tempdir().unwrap();
        let ver_path = tmp.path().join("version.json");
        let bak_path = tmp.path().join("version.json.bak");
        let original = r#"{"id":"fabric-loader-0.15.0-1.21.4","mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient"}"#;
        fs::write(&ver_path, original).unwrap();

        // Simulate partial overwrite followed by failure -> must restore original version.json
        let failed: Result<()> = run_version_json_transaction(&ver_path, &bak_path, || {
            fs::write(&ver_path, r#"{"id":"corrupted-partial"}"#).unwrap();
            Err(WmlError::Loader {
                loader: "fabric".into(),
                message: "simulated download failure".into(),
            })
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_to_string(&ver_path).unwrap(), original);
        assert!(!bak_path.exists());

        // Simulate successful upgrade -> keeps new version.json and cleans .bak
        let updated = r#"{"id":"fabric-loader-0.16.10-1.21.4"}"#;
        run_version_json_transaction(&ver_path, &bak_path, || {
            fs::write(&ver_path, updated).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&ver_path).unwrap(), updated);
        assert!(!bak_path.exists());
    }
}
