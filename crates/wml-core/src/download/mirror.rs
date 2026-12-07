use crate::config::DownloadSource;

/// Resolves official download endpoints for game manifests, assets, libraries, and mod loaders.
#[derive(Debug, Clone, Copy)]
pub struct MirrorConfig {
    pub source: DownloadSource,
}

impl MirrorConfig {
    pub fn new(source: DownloadSource) -> Self {
        Self { source }
    }

    pub fn official() -> Self {
        Self {
            source: DownloadSource::Official,
        }
    }

    pub fn version_manifest_url(&self) -> &'static str {
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
    }

    pub fn rewrite_mojang_url(&self, url: &str) -> String {
        url.to_string()
    }

    pub fn asset_object_url(&self, hash: &str) -> String {
        let prefix = &hash[..2.min(hash.len())];
        format!("https://resources.download.minecraft.net/{prefix}/{hash}")
    }

    pub fn fabric_meta_base(&self) -> &'static str {
        "https://meta.fabricmc.net"
    }

    pub fn quilt_meta_base(&self) -> &'static str {
        "https://meta.quiltmc.org"
    }

    pub fn rewrite_maven_url(&self, url: &str) -> String {
        url.to_string()
    }

    pub fn forge_versions_api(&self, _mc_version: &str) -> String {
        "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml".to_string()
    }

    pub fn neoforge_versions_api(&self) -> &'static str {
        "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge"
    }

    pub fn neoforge_legacy_versions_api(&self) -> &'static str {
        "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/forge"
    }
}
