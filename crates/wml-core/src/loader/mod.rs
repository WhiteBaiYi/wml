pub mod fabric;
pub mod forgelike;

use std::fs;

use chrono::Utc;
use tracing::{info, warn};

use crate::config::{Config, InstanceConfig, JavaPreference, LauncherState, StoragePaths};
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::loader::fabric::{fetch_fabric_like_profile, list_fabric_like_versions};
use crate::loader::forgelike::{install_forgelike, list_forge_versions, list_neoforge_versions};
use crate::minecraft::{
    ensure_version_files, fetch_vanilla_metadata, validate_instance_name, InstallState, Instance,
    InstanceRegistry, LoaderKind, VersionMetadata,
};
use crate::events::{format_bytes, format_speed, EventSink, EventSinkExt, SpinnerGuard};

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
    paths.ensure_base_dirs()?;

    for alias in req.aliases {
        crate::minecraft::instance::validate_alias(alias)?;
    }

    let zh = crate::i18n::is_zh();

    // Step 1: Fetch vanilla manifest & version metadata
    sink.next_step(crate::i18n::tr(
        "Fetching Minecraft version manifest & metadata",
        "获取 Minecraft 版本清单与元数据",
    ));
    let manifest_spin = SpinnerGuard::start(
        sink,
        if zh {
            format!("正在解析 Minecraft {} ({})...", req.mc_version, mirror.source)
        } else {
            format!("Resolving Minecraft {} ({})...", req.mc_version, mirror.source)
        },
    );
    let vanilla_res = fetch_vanilla_metadata(req.mc_version, downloader, mirror).await;
    manifest_spin.finish();
    let (resolved_mc_version, vanilla_meta) = vanilla_res?;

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

    sink.ok(if zh {
        if resuming_incomplete {
            format!(
                "已解析 Minecraft {} (需要 Java {}+，继续修复未完成实例 '{}' [ID: {}])",
                resolved_mc_version,
                vanilla_meta.required_java_major(),
                pre_instance.name,
                pre_instance.id
            )
        } else {
            format!(
                "已解析 Minecraft {} (需要 Java {}+，已预注册实例 '{}' [ID: {}])",
                resolved_mc_version,
                vanilla_meta.required_java_major(),
                pre_instance.name,
                pre_instance.id
            )
        }
    } else if resuming_incomplete {
        format!(
            "Resolved Minecraft {} (Java {}+ required, resuming incomplete instance '{}' [ID: {}])",
            resolved_mc_version,
            vanilla_meta.required_java_major(),
            pre_instance.name,
            pre_instance.id
        )
    } else {
        format!(
            "Resolved Minecraft {} (Java {}+ required, pre-registered instance '{}' [ID: {}])",
            resolved_mc_version,
            vanilla_meta.required_java_major(),
            pre_instance.name,
            pre_instance.id
        )
    });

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
        zh,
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
    sink.next_step(crate::i18n::tr(
        "Finalizing instance configuration",
        "写入实例配置与元数据",
    ));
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
        inst_cfg.save_with_comments(&inst_cfg_path, crate::i18n::current_language())?;
    }
    registry.save(&paths.instances_file())?;

    if req.select_after || state.selected_instance.is_none() {
        state.selected_instance = Some(instance.name.clone());
        state.save(&paths.state_file())?;
        sink.ok(if zh {
            format!(
                "已保存实例 '{}' (ID: {}) 并设为默认实例",
                instance.name, instance.id
            )
        } else {
            format!(
                "Saved instance '{}' (ID: {}) and set as default",
                instance.name, instance.id
            )
        });
    } else {
        sink.ok(if zh {
            format!("已保存实例 '{}' (ID: {})", instance.name, instance.id)
        } else {
            format!("Saved instance '{}' (ID: {})", instance.name, instance.id)
        });
    }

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
    zh: bool,
) -> Result<(Option<String>, VersionMetadata)> {
    let inst_dir = paths.version_dir(instance_name);
    fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;

    // Step 2: Download vanilla client JAR (needed early for Forge/NeoForge processors)
    sink.next_step(crate::i18n::tr(
        "Downloading Minecraft client JAR",
        "下载 Minecraft 客户端 JAR",
    ));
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
                },
                sink,
            )
            .await?;
        if stats.downloaded {
            sink.ok(if zh {
                format!(
                    "已下载 {label} ({}, {})",
                    format_bytes(stats.bytes),
                    format_speed(stats.bytes, stats.elapsed)
                )
            } else {
                format!(
                    "Downloaded {label} ({}, {})",
                    format_bytes(stats.bytes),
                    format_speed(stats.bytes, stats.elapsed)
                )
            });
        } else {
            sink.ok(if zh {
                format!("复用已校验缓存 {label} ({})", format_bytes(stats.bytes))
            } else {
                format!(
                    "Using verified cached {label} ({})",
                    format_bytes(stats.bytes)
                )
            });
        }
    }

    // Optional Step 3: Install Mod Loader
    let (resolved_loader_ver, final_meta) = match req.loader {
        LoaderKind::Vanilla => (None, vanilla_meta),
        LoaderKind::Fabric | LoaderKind::Quilt => {
            sink.next_step(if zh {
                format!("安装 {} 加载器", req.loader)
            } else {
                format!("Installing {} loader", req.loader)
            });
            let spin = SpinnerGuard::start(
                sink,
                if zh {
                    format!(
                        "正在获取 Minecraft {} 的 {} 配置...",
                        resolved_mc_version, req.loader
                    )
                } else {
                    format!(
                        "Fetching {} profile for Minecraft {}...",
                        req.loader, resolved_mc_version
                    )
                },
            );
            let res = fetch_fabric_like_profile(
                req.loader,
                resolved_mc_version,
                req.loader_version,
                downloader,
                mirror,
            )
            .await;
            spin.finish();
            let (ver, child_meta) = res?;
            sink.ok(if zh {
                format!(
                    "已解析 {} {} ({} 个加载器依赖)",
                    req.loader,
                    ver,
                    child_meta.libraries.len()
                )
            } else {
                format!(
                    "Resolved {} {} ({} loader libraries)",
                    req.loader,
                    ver,
                    child_meta.libraries.len()
                )
            });
            let merged = vanilla_meta.merge_child(&child_meta);
            (Some(ver), merged)
        }
        LoaderKind::Forge | LoaderKind::NeoForge => {
            sink.next_step(if zh {
                format!("安装 {} 加载器", req.loader)
            } else {
                format!("Installing {} loader", req.loader)
            });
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
    ensure_version_files(
        &final_meta,
        resolved_mc_version,
        instance_name,
        paths,
        &game_dir,
        downloader,
        mirror,
        sink,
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
