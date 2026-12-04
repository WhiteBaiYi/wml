use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, WmlError};
use crate::minecraft::libraries::maven_identity;
use crate::minecraft::rules::Rule;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionMetadata {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jar: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub version_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_class: Option<String>,
    /// Legacy (pre-1.13) flat game arguments string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minecraft_arguments: Option<String>,
    /// Modern (1.13+) structured JVM and game arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_index: Option<AssetIndexInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<VersionDownloads>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_version: Option<JavaVersionInfo>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logging: Option<LoggingSection>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<ArgumentEntry>,
    #[serde(default)]
    pub jvm: Vec<ArgumentEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgumentEntry {
    Simple(String),
    Conditional {
        #[serde(default)]
        rules: Vec<Rule>,
        value: StringOrVec,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    pub fn as_slice_vec(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexInfo {
    pub id: String,
    pub sha1: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub total_size: u64,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VersionDownloads {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<DownloadArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<DownloadArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadArtifact {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionInfo {
    #[serde(default)]
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<LibraryDownloads>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<Rule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<ExtractRules>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibraryDownloads {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<DownloadArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifiers: Option<HashMap<String, DownloadArtifact>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtractRules {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<ClientLogging>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientLogging {
    pub argument: String,
    pub file: LoggingFile,
    #[serde(rename = "type", default)]
    pub log_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingFile {
    pub id: String,
    pub sha1: String,
    #[serde(default)]
    pub size: u64,
    pub url: String,
}

impl VersionMetadata {
    pub fn load_file(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        serde_json::from_str(&content)
            .map_err(|e| WmlError::json(format!("parsing version metadata '{}'", path.display()), e))
    }

    pub fn save_file(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| WmlError::json("serializing version metadata", e))?;
        fs::write(path, content).map_err(|e| WmlError::io_path(path, e))?;
        Ok(())
    }

    /// Merges a child (mod loader) `VersionMetadata` on top of a parent (vanilla) `VersionMetadata`.
    /// Child libraries override parent libraries sharing the same Maven `group:artifact:classifier`.
    pub fn merge_child(&self, child: &VersionMetadata) -> VersionMetadata {
        let mut merged = self.clone();
        merged.id = child.id.clone();
        merged.inherits_from = None;
        if child.jar.is_some() {
            merged.jar = child.jar.clone();
        } else if merged.jar.is_none() {
            merged.jar = Some(self.id.clone());
        }
        if child.version_type.is_some() {
            merged.version_type = child.version_type.clone();
        }
        if child.main_class.is_some() {
            merged.main_class = child.main_class.clone();
        }
        if child.minecraft_arguments.is_some() {
            merged.minecraft_arguments = child.minecraft_arguments.clone();
        }
        if child.asset_index.is_some() {
            merged.asset_index = child.asset_index.clone();
        }
        if child.assets.is_some() {
            merged.assets = child.assets.clone();
        }
        if child.downloads.is_some() {
            merged.downloads = child.downloads.clone();
        }
        if child.java_version.is_some() {
            merged.java_version = child.java_version.clone();
        }
        if child.logging.is_some() {
            merged.logging = child.logging.clone();
        }

        // Merge arguments: parent + child.
        if let Some(child_args) = &child.arguments {
            let mut combined = merged.arguments.clone().unwrap_or_default();
            combined.jvm.extend(child_args.jvm.clone());
            combined.game.extend(child_args.game.clone());
            merged.arguments = Some(combined);
        }

        // Merge libraries: child libraries come first and override matching parent Maven IDs.
        let mut seen = std::collections::HashSet::new();
        let mut libs = Vec::with_capacity(child.libraries.len() + self.libraries.len());
        for lib in &child.libraries {
            if let Some(id) = maven_identity(&lib.name) {
                if seen.insert(id) {
                    libs.push(lib.clone());
                }
            } else {
                libs.push(lib.clone());
            }
        }
        for lib in &self.libraries {
            if let Some(id) = maven_identity(&lib.name) {
                // Keep native-classifier variants distinct from normal artifacts
                let key = if lib.natives.is_some() {
                    format!("{id}:natives")
                } else {
                    id
                };
                if seen.insert(key) {
                    libs.push(lib.clone());
                }
            } else {
                libs.push(lib.clone());
            }
        }
        merged.libraries = libs;
        merged
    }

    pub fn effective_asset_index_id(&self) -> String {
        if let Some(idx) = &self.asset_index {
            return idx.id.clone();
        }
        self.assets.clone().unwrap_or_else(|| "legacy".to_string())
    }

    pub fn required_java_major(&self) -> u32 {
        if let Some(jv) = &self.java_version {
            return jv.major_version;
        }
        // Fallback heuristic for older manifests that omit javaVersion.
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_fabric_child_over_vanilla_parent() {
        let parent: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "1.21.4",
                "mainClass": "net.minecraft.client.main.Main",
                "arguments": { "game": ["--version", "${version_name}"], "jvm": ["-Dfoo=1"] },
                "libraries": [
                    { "name": "org.ow2.asm:asm:9.6" },
                    { "name": "com.google.guava:guava:32.1.2-jre" }
                ]
            }"#,
        )
        .expect("parent");

        let child: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "fabric-loader-0.16.10-1.21.4",
                "inheritsFrom": "1.21.4",
                "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
                "arguments": { "game": [], "jvm": ["-DFabricMcEmu=net.minecraft.client.main.Main"] },
                "libraries": [
                    { "name": "org.ow2.asm:asm:9.7.1", "url": "https://maven.fabricmc.net/" },
                    { "name": "net.fabricmc:fabric-loader:0.16.10", "url": "https://maven.fabricmc.net/" }
                ]
            }"#,
        )
        .expect("child");

        let merged = parent.merge_child(&child);
        assert_eq!(
            merged.main_class.as_deref(),
            Some("net.fabricmc.loader.impl.launch.knot.KnotClient")
        );
        assert_eq!(merged.jar.as_deref(), Some("1.21.4"));
        let names: Vec<&str> = merged.libraries.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"org.ow2.asm:asm:9.7.1"));
        assert!(!names.contains(&"org.ow2.asm:asm:9.6"));
        assert!(names.contains(&"com.google.guava:guava:32.1.2-jre"));
        assert_eq!(merged.arguments.as_ref().expect("args").jvm.len(), 2);
    }
}
