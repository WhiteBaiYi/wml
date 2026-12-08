use serde::Deserialize;

use crate::download::{Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::minecraft::{LoaderKind, VersionMetadata};

#[derive(Debug, Deserialize)]
struct FabricLoaderEntry {
    loader: FabricLoaderInfo,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderInfo {
    version: String,
    #[serde(default)]
    stable: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LoaderVersionSummary {
    pub version: String,
    pub stable: bool,
}

/// Lists available Fabric or Quilt loader versions for a given Minecraft version.
pub async fn list_fabric_like_versions(
    kind: LoaderKind,
    mc_version: &str,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<Vec<LoaderVersionSummary>> {
    let (base, api_ver) = match kind {
        LoaderKind::Fabric => (mirror.fabric_meta_base(), "v2"),
        LoaderKind::Quilt => (mirror.quilt_meta_base(), "v3"),
        other => {
            return Err(WmlError::Loader {
                loader: other.to_string(),
                message: "not a Fabric-compatible loader".into(),
            });
        }
    };

    let url = format!("{base}/{api_ver}/versions/loader/{mc_version}");
    let entries: Vec<FabricLoaderEntry> = downloader.get_json(&url).await.map_err(|e| {
        WmlError::Loader {
            loader: kind.to_string(),
            message: format!("failed to fetch {kind} versions for Minecraft {mc_version}: {e}"),
        }
    })?;

    Ok(entries
        .into_iter()
        .map(|e| LoaderVersionSummary {
            version: e.loader.version,
            stable: e.loader.stable,
        })
        .collect())
}

/// Fetches the merged-ready Fabric or Quilt `VersionMetadata` profile JSON.
pub async fn fetch_fabric_like_profile(
    kind: LoaderKind,
    mc_version: &str,
    loader_version: Option<&str>,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<(String, VersionMetadata)> {
    let chosen_version = match loader_version {
        Some(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => {
            let versions = list_fabric_like_versions(kind, mc_version, downloader, mirror).await?;
            versions
                .iter()
                .find(|v| v.stable)
                .or_else(|| versions.first())
                .map(|v| v.version.clone())
                .ok_or_else(|| WmlError::Loader {
                    loader: kind.to_string(),
                    message: format!("no {kind} loader versions found for Minecraft {mc_version}"),
                })?
        }
    };

    let (base, api_ver) = match kind {
        LoaderKind::Fabric => (mirror.fabric_meta_base(), "v2"),
        LoaderKind::Quilt => (mirror.quilt_meta_base(), "v3"),
        other => {
            return Err(WmlError::Loader {
                loader: other.to_string(),
                message: "not a Fabric-compatible loader".into(),
            });
        }
    };

    let profile_url =
        format!("{base}/{api_ver}/versions/loader/{mc_version}/{chosen_version}/profile/json");
    let meta: VersionMetadata =
        downloader
            .get_json(&profile_url)
            .await
            .map_err(|e| WmlError::Loader {
                loader: kind.to_string(),
                message: format!(
                    "failed to fetch {kind} {chosen_version} profile for Minecraft {mc_version}: {e}"
                ),
            })?;

    Ok((chosen_version, meta))
}
