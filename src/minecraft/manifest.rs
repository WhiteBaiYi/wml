use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::download::{Downloader, MirrorConfig};
use crate::error::{Result, WmlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum VersionFilter {
    #[default]
    Release,
    Snapshot,
    #[value(name = "old_beta", alias = "old-beta")]
    OldBeta,
    #[value(name = "old_alpha", alias = "old-alpha")]
    OldAlpha,
    All,
}

impl VersionFilter {
    pub fn matches(&self, version_type: &str) -> bool {
        match self {
            Self::All => true,
            Self::Release => version_type == "release",
            Self::Snapshot => version_type == "snapshot",
            Self::OldBeta => version_type == "old_beta",
            Self::OldAlpha => version_type == "old_alpha",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionManifest {
    pub latest: LatestVersions,
    pub versions: Vec<ManifestVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: Option<String>,
}

impl VersionManifest {
    pub async fn fetch(downloader: &Downloader, mirror: &MirrorConfig) -> Result<Self> {
        let url = mirror.version_manifest_url();
        downloader.get_json(url).await
    }

    pub fn find(&self, version_id: &str) -> Result<&ManifestVersion> {
        let resolved_id = match version_id {
            "latest" | "latest-release" => self.latest.release.as_str(),
            "latest-snapshot" => self.latest.snapshot.as_str(),
            other => other,
        };
        self.versions
            .iter()
            .find(|v| v.id == resolved_id)
            .ok_or_else(|| WmlError::VersionNotFound {
                version: version_id.to_string(),
            })
    }

    pub fn filter(
        &self,
        filter: VersionFilter,
        search: Option<&str>,
        limit: Option<usize>,
    ) -> Vec<&ManifestVersion> {
        let query = search.map(|s| s.to_ascii_lowercase());
        let iter = self.versions.iter().filter(|v| {
            if !filter.matches(&v.version_type) {
                return false;
            }
            if let Some(q) = &query {
                if !v.id.to_ascii_lowercase().contains(q) {
                    return false;
                }
            }
            true
        });

        match limit {
            Some(n) => iter.take(n).collect(),
            None => iter.collect(),
        }
    }
}
