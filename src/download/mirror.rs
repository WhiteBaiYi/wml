use crate::config::DownloadSource;

#[derive(Debug, Clone, Copy)]
pub struct MirrorConfig {
    pub source: DownloadSource,
}

impl MirrorConfig {
    pub fn new(source: DownloadSource) -> Self {
        Self { source }
    }

    pub fn version_manifest_url(&self) -> &'static str {
        match self.source {
            DownloadSource::Official => {
                "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
            }
            DownloadSource::Bmclapi => {
                "https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json"
            }
        }
    }

    pub fn rewrite_mojang_url(&self, url: &str) -> String {
        match self.source {
            DownloadSource::Official => url.to_string(),
            DownloadSource::Bmclapi => url
                .replace("https://launchermeta.mojang.com", "https://bmclapi2.bangbang93.com")
                .replace("https://launcher.mojang.com", "https://bmclapi2.bangbang93.com")
                .replace("https://piston-meta.mojang.com", "https://bmclapi2.bangbang93.com")
                .replace("https://piston-data.mojang.com", "https://bmclapi2.bangbang93.com")
                .replace(
                    "https://libraries.minecraft.net",
                    "https://bmclapi2.bangbang93.com/maven",
                )
                .replace(
                    "https://resources.download.minecraft.net",
                    "https://bmclapi2.bangbang93.com/assets",
                ),
        }
    }

    pub fn asset_object_url(&self, hash: &str) -> String {
        let prefix = &hash[..2.min(hash.len())];
        match self.source {
            DownloadSource::Official => {
                format!("https://resources.download.minecraft.net/{prefix}/{hash}")
            }
            DownloadSource::Bmclapi => {
                format!("https://bmclapi2.bangbang93.com/assets/{prefix}/{hash}")
            }
        }
    }

    pub fn fabric_meta_base(&self) -> &'static str {
        match self.source {
            DownloadSource::Official => "https://meta.fabricmc.net",
            DownloadSource::Bmclapi => "https://bmclapi2.bangbang93.com/fabric-meta",
        }
    }

    pub fn quilt_meta_base(&self) -> &'static str {
        "https://meta.quiltmc.org"
    }

    pub fn rewrite_maven_url(&self, url: &str) -> String {
        match self.source {
            DownloadSource::Official => url.to_string(),
            DownloadSource::Bmclapi => url
                .replace(
                    "https://maven.fabricmc.net",
                    "https://bmclapi2.bangbang93.com/maven",
                )
                .replace(
                    "https://maven.minecraftforge.net",
                    "https://bmclapi2.bangbang93.com/maven",
                )
                .replace(
                    "https://files.minecraftforge.net/maven",
                    "https://bmclapi2.bangbang93.com/maven",
                )
                .replace(
                    "https://maven.neoforged.net/releases",
                    "https://bmclapi2.bangbang93.com/maven",
                )
                .replace(
                    "https://libraries.minecraft.net",
                    "https://bmclapi2.bangbang93.com/maven",
                ),
        }
    }

    pub fn forge_versions_api(&self, mc_version: &str) -> String {
        match self.source {
            DownloadSource::Official => {
                "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml"
                    .to_string()
            }
            DownloadSource::Bmclapi => {
                format!("https://bmclapi2.bangbang93.com/forge/minecraft/{mc_version}")
            }
        }
    }

    pub fn neoforge_versions_api(&self) -> &'static str {
        "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge"
    }

    pub fn neoforge_legacy_versions_api(&self) -> &'static str {
        "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/forge"
    }
}
