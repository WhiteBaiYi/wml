use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tracing::info;

use crate::config::StoragePaths;
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::minecraft::version::VersionMetadata;

#[derive(Debug, Deserialize)]
pub struct AssetIndexDocument {
    #[serde(default)]
    pub objects: HashMap<String, AssetObject>,
    #[serde(default)]
    pub r#virtual: bool,
    #[serde(default)]
    pub map_to_resources: bool,
}

#[derive(Debug, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    #[serde(default)]
    pub size: u64,
}

use crate::events::{params_from, EventSink, EventSinkExt};

/// Downloads the asset index and all asset objects for the given version.
/// Also handles legacy `virtual` and pre-1.6 `map_to_resources` mappings.
pub async fn ensure_assets(
    version: &VersionMetadata,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<AssetIndexDocument> {
    ensure_assets_inner(version, paths, game_dir, downloader, mirror, sink, false).await
}

/// Fast launch-time asset verification: only downloads missing or size-mismatched asset objects
/// and skips emitting batch download progress when all objects are already present locally.
pub async fn ensure_assets_fast(
    version: &VersionMetadata,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<AssetIndexDocument> {
    ensure_assets_inner(version, paths, game_dir, downloader, mirror, sink, true).await
}

async fn ensure_assets_inner(
    version: &VersionMetadata,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    fast_launch_check: bool,
) -> Result<AssetIndexDocument> {
    let Some(asset_index) = &version.asset_index else {
        sink.notice_info("assets_not_required", Default::default());
        return Ok(AssetIndexDocument {
            objects: HashMap::new(),
            r#virtual: false,
            map_to_resources: false,
        });
    };

    let indexes_dir = paths.asset_indexes_dir();
    fs::create_dir_all(&indexes_dir).map_err(|e| WmlError::io_path(&indexes_dir, e))?;

    let index_path = indexes_dir.join(format!("{}.json", asset_index.id));
    let primary_url = mirror.rewrite_mojang_url(&asset_index.url);
    let mut urls = vec![primary_url.clone()];
    if primary_url != asset_index.url {
        urls.push(asset_index.url.clone());
    }

    if !(fast_launch_check
        && index_path.is_file()
        && (asset_index.size == 0
            || fs::metadata(&index_path).map(|m| m.len()).unwrap_or(0) == asset_index.size))
    {
        downloader
            .download_file(&DownloadTask {
                urls,
                dest: index_path.clone(),
                checksum: Some(Checksum::Sha1(asset_index.sha1.clone())),
                label: format!("asset-index:{}", asset_index.id),
                expected_size: (asset_index.size > 0).then_some(asset_index.size),
            })
            .await?;
    }

    let content =
        fs::read_to_string(&index_path).map_err(|e| WmlError::io_path(&index_path, e))?;
    let doc: AssetIndexDocument = serde_json::from_str(&content)
        .map_err(|e| WmlError::json(format!("parsing asset index '{}'", index_path.display()), e))?;

    let objects_dir = paths.asset_objects_dir();
    let mut tasks = Vec::with_capacity(doc.objects.len());
    let mut seen_hashes = std::collections::HashSet::new();

    for (logical_name, obj) in &doc.objects {
        if obj.hash.len() < 2 || !seen_hashes.insert(obj.hash.clone()) {
            continue;
        }
        let prefix = &obj.hash[0..2];
        let dest = objects_dir.join(prefix).join(&obj.hash);
        if fast_launch_check && dest.is_file() {
            let size_ok = obj.size == 0
                || fs::metadata(&dest).map(|m| m.len()).unwrap_or(0) == obj.size;
            if size_ok {
                continue;
            }
        }
        let primary = mirror.asset_object_url(&obj.hash);
        let official = format!(
            "https://resources.download.minecraft.net/{prefix}/{}",
            obj.hash
        );
        let mut obj_urls = vec![primary.clone()];
        if primary != official {
            obj_urls.push(official);
        }
        tasks.push(DownloadTask {
            urls: obj_urls,
            dest,
            checksum: Some(Checksum::Sha1(obj.hash.clone())),
            label: logical_name.clone(),
            expected_size: (obj.size > 0).then_some(obj.size),
        });
    }

    if !tasks.is_empty() {
        info!(count = tasks.len(), index = %asset_index.id, "ensuring Minecraft assets");
        let _stats = downloader.download_many("download_assets", tasks, sink).await?;
    } else {
        info!(index = %asset_index.id, total = seen_hashes.len(), "all Minecraft assets verified locally");
    }

    if doc.r#virtual || asset_index.id == "legacy" {
        let virtual_root = paths.asset_virtual_dir().join(&asset_index.id);
        materialize_mapped_assets(&objects_dir, &virtual_root, &doc.objects)?;
        sink.completed(
            "mapped_virtual_assets",
            params_from([("path", virtual_root.display().to_string())]),
        );
    }
    if doc.map_to_resources || asset_index.id == "pre-1.6" {
        let resources_root = game_dir.join("resources");
        materialize_mapped_assets(&objects_dir, &resources_root, &doc.objects)?;
        sink.completed(
            "mapped_pre16_resources",
            params_from([("path", resources_root.display().to_string())]),
        );
    }

    Ok(doc)
}

fn materialize_mapped_assets(
    objects_dir: &Path,
    target_root: &Path,
    objects: &HashMap<String, AssetObject>,
) -> Result<()> {
    for (rel_name, obj) in objects {
        if obj.hash.len() < 2 {
            continue;
        }
        let src = objects_dir.join(&obj.hash[0..2]).join(&obj.hash);
        if !src.is_file() {
            continue;
        }
        let dest = safe_join(target_root, rel_name)?;
        if dest.is_file() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        fs::copy(&src, &dest).map_err(|e| WmlError::io_path(&dest, e))?;
    }
    Ok(())
}

fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut out = root.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::CurDir => {}
            _ => {
                return Err(WmlError::UnsafeArchivePath {
                    entry: rel.to_string(),
                });
            }
        }
    }
    Ok(out)
}
