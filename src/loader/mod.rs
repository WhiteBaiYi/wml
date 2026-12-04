pub mod fabric;
pub mod forgelike;

use std::fs;
use std::path::Path;

use chrono::Utc;
use tracing::info;

use crate::config::{Config, StoragePaths};
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::loader::fabric::{fetch_fabric_like_profile, list_fabric_like_versions};
use crate::loader::forgelike::{install_forgelike, list_forge_versions, list_neoforge_versions};
use crate::minecraft::{
    ensure_version_files, fetch_vanilla_metadata, validate_instance_name, Instance,
    InstanceRegistry, LoaderKind,
};
use crate::ui::{format_bytes, format_speed, StepReporter};

pub use fabric::LoaderVersionSummary;

pub struct InstallRequest<'a> {
    pub mc_version: &'a str,
    pub instance_name: Option<&'a str>,
    pub aliases: &'a [String],
    pub loader: LoaderKind,
    pub loader_version: Option<&'a str>,
    pub isolated: bool,
    pub java_override: Option<&'a Path>,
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
/// with segmented step-by-step progress output.
pub async fn install_instance(
    req: &InstallRequest<'_>,
    paths: &StoragePaths,
    config: &mut Config,
    registry: &mut InstanceRegistry,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    reporter: &StepReporter,
) -> Result<Instance> {
    paths.ensure_base_dirs()?;

    for alias in req.aliases {
        crate::minecraft::instance::validate_alias(alias)?;
    }

    let zh = crate::i18n::is_zh();

    // Step 1: Fetch vanilla manifest & version metadata
    reporter.next_step(crate::i18n::tr(
        "Fetching Minecraft version manifest & metadata",
        "获取 Minecraft 版本清单与元数据",
    ));
    let manifest_spin = reporter.spinner(&if zh {
        format!("正在解析 Minecraft {} ({})...", req.mc_version, mirror.source)
    } else {
        format!("Resolving Minecraft {} ({})...", req.mc_version, mirror.source)
    });
    let vanilla_res = fetch_vanilla_metadata(req.mc_version, downloader, mirror).await;
    manifest_spin.finish_and_clear();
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
    if registry.instances.contains_key(&instance_name) && !req.force {
        return Err(WmlError::InstanceAlreadyExists {
            name: instance_name,
        });
    }

    reporter.ok(&if zh {
        format!(
            "已解析 Minecraft {} (需要 Java {}+，实例名 '{}')",
            resolved_mc_version,
            vanilla_meta.required_java_major(),
            instance_name
        )
    } else {
        format!(
            "Resolved Minecraft {} (Java {}+ required, instance '{}')",
            resolved_mc_version,
            vanilla_meta.required_java_major(),
            instance_name
        )
    });

    let inst_dir = paths.version_dir(&instance_name);
    fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;

    // Step 2: Download vanilla client JAR (needed early for Forge/NeoForge processors)
    reporter.next_step(crate::i18n::tr(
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
                reporter,
            )
            .await?;
        if stats.downloaded {
            reporter.ok(&if zh {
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
            reporter.ok(&if zh {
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
            reporter.next_step(&if zh {
                format!("安装 {} 加载器", req.loader)
            } else {
                format!("Installing {} loader", req.loader)
            });
            let spin = reporter.spinner(&if zh {
                format!(
                    "正在获取 Minecraft {} 的 {} 配置...",
                    resolved_mc_version, req.loader
                )
            } else {
                format!(
                    "Fetching {} profile for Minecraft {}...",
                    req.loader, resolved_mc_version
                )
            });
            let res = fetch_fabric_like_profile(
                req.loader,
                &resolved_mc_version,
                req.loader_version,
                downloader,
                mirror,
            )
            .await;
            spin.finish_and_clear();
            let (ver, child_meta) = res?;
            reporter.ok(&if zh {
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
            reporter.next_step(&if zh {
                format!("安装 {} 加载器", req.loader)
            } else {
                format!("Installing {} loader", req.loader)
            });
            let java_opt = req.java_override.or(config.java_path.as_deref());
            let (ver, child_meta) = install_forgelike(
                req.loader,
                &resolved_mc_version,
                req.loader_version,
                &client_jar,
                vanilla_meta.required_java_major(),
                java_opt,
                paths,
                downloader,
                mirror,
                reporter,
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
        &resolved_mc_version,
        &instance_name,
        paths,
        &game_dir,
        downloader,
        mirror,
        reporter,
    )
    .await?;

    // Final Step: Register instance metadata
    reporter.next_step(crate::i18n::tr(
        "Finalizing instance configuration",
        "写入实例配置与元数据",
    ));
    let preserved_aliases = registry
        .instances
        .get(&instance_name)
        .map(|old| old.aliases.clone())
        .unwrap_or_default();

    let instance = registry.upsert(Instance {
        id: 0,
        name: instance_name.clone(),
        aliases: preserved_aliases,
        minecraft_version: resolved_mc_version,
        loader: req.loader,
        loader_version: resolved_loader_ver,
        version_id: final_meta.id.clone(),
        isolated: req.isolated,
        created_at: Utc::now(),
        last_played: None,
        java_path: req.java_override.map(Path::to_path_buf),
        max_memory_mb: None,
    });

    for alias in req.aliases {
        registry.add_alias(&instance.name, alias)?;
    }
    let instance = registry.get(&instance.name)?.clone();
    registry.save(&paths.instances_file())?;

    if req.select_after || config.selected_instance.is_none() {
        config.selected_instance = Some(instance.name.clone());
        config.save(&paths.config_file())?;
        reporter.ok(&if zh {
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
        reporter.ok(&if zh {
            format!("已保存实例 '{}' (ID: {})", instance.name, instance.id)
        } else {
            format!("Saved instance '{}' (ID: {})", instance.name, instance.id)
        });
    }

    info!(id = instance.id, instance = %instance.name, loader = %instance.loader, "installation complete");
    Ok(instance)
}

/// Returns the exact number of segmented steps `install_instance` performs for a given loader.
pub fn install_step_count(loader: LoaderKind) -> usize {
    match loader {
        LoaderKind::Vanilla => 6,
        _ => 7,
    }
}
