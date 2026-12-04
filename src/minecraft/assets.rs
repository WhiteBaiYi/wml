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

use crate::ui::StepReporter;

/// Downloads the asset index and all asset objects for the given version.
/// Also handles legacy `virtual` and pre-1.6 `map_to_resources` mappings.
pub async fn ensure_assets(
    version: &VersionMetadata,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    reporter: &StepReporter,
) -> Result<AssetIndexDocument> {
    let Some(asset_index) = &version.asset_index else {
        reporter.detail("No asset index required for this version");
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

    let idx_spin = reporter.spinner(&format!("Fetching asset index {}...", asset_index.id));
    let idx_res = downloader
        .download_file(&DownloadTask {
            urls,
            dest: index_path.clone(),
            checksum: Some(Checksum::Sha1(asset_index.sha1.clone())),
            label: format!("asset-index:{}", asset_index.id),
        })
        .await;
    idx_spin.finish_and_clear();
    idx_res?;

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
        });
    }

    info!(count = tasks.len(), index = %asset_index.id, "ensuring Minecraft assets");
    reporter.detail(&format!(
        "Asset index '{}' references {} unique objects",
        asset_index.id,
        tasks.len()
    ));
    let stats = downloader
        .download_many("Downloading assets", tasks, reporter)
        .await?;
    reporter.ok(&stats.format_summary("Assets"));

    if doc.r#virtual || asset_index.id == "legacy" {
        let virtual_root = paths.asset_virtual_dir().join(&asset_index.id);
        let spin = reporter.spinner("Mapping legacy virtual assets...");
        let res = materialize_mapped_assets(&objects_dir, &virtual_root, &doc.objects);
        spin.finish_and_clear();
        res?;
        reporter.ok(&format!(
            "Mapped legacy virtual assets to {}",
            virtual_root.display()
        ));
    }
    if doc.map_to_resources || asset_index.id == "pre-1.6" {
        let resources_root = game_dir.join("resources");
        let spin = reporter.spinner("Mapping pre-1.6 resources...");
        let res = materialize_mapped_assets(&objects_dir, &resources_root, &doc.objects);
        spin.finish_and_clear();
        res?;
        reporter.ok(&format!(
            "Mapped pre-1.6 resources to {}",
            resources_root.display()
        ));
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
