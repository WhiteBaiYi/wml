use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::config::StoragePaths;
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::minecraft::assets::ensure_assets;
use crate::minecraft::libraries::{extract_natives, resolve_libraries};
use crate::minecraft::manifest::VersionManifest;
use crate::minecraft::rules::RuleContext;
use crate::minecraft::version::VersionMetadata;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    #[default]
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    #[value(name = "neoforge", alias = "neo-forge")]
    NeoForge,
}

impl fmt::Display for LoaderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vanilla => write!(f, "vanilla"),
            Self::Fabric => write!(f, "fabric"),
            Self::Quilt => write!(f, "quilt"),
            Self::Forge => write!(f, "forge"),
            Self::NeoForge => write!(f, "neoforge"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstallState {
    #[default]
    Ready,
    Installing,
    Failed,
}

impl fmt::Display for InstallState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready => write!(f, "ready"),
            Self::Installing => write!(f, "installing"),
            Self::Failed => write!(f, "failed"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instance {
    /// Stable auto-assigned numeric ID (1, 2, 3, ...) allowing quick launch via `wml <id>`.
    #[serde(default)]
    pub id: u32,
    pub name: String,
    /// Optional short aliases allowing quick launch via `wml <alias>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Installation lifecycle state (pre-registered as `installing` before creating files).
    #[serde(default)]
    pub state: InstallState,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_version: Option<String>,
    /// Effective version JSON ID (e.g. `1.21.4` or `neoforge-21.4.120`).
    pub version_id: String,
    #[serde(default = "default_true")]
    pub isolated: bool,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_mb: Option<u32>,
}

fn default_true() -> bool {
    true
}

impl Instance {
    pub fn instance_dir(&self, paths: &StoragePaths) -> PathBuf {
        paths.version_dir(&self.name)
    }

    pub fn version_json_path(&self, paths: &StoragePaths) -> PathBuf {
        self.instance_dir(paths).join("version.json")
    }

    pub fn client_jar_path(&self, paths: &StoragePaths) -> PathBuf {
        self.instance_dir(paths)
            .join(format!("{}.jar", self.minecraft_version))
    }

    pub fn natives_dir(&self, paths: &StoragePaths) -> PathBuf {
        self.instance_dir(paths).join("natives")
    }

    pub fn game_dir(&self, paths: &StoragePaths, global_isolate: bool) -> PathBuf {
        if self.isolated && global_isolate {
            self.instance_dir(paths)
        } else {
            paths.data_dir.clone()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InstanceRegistry {
    #[serde(default)]
    pub next_id: u32,
    pub instances: BTreeMap<String, Instance>,
}

impl InstanceRegistry {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut reg: Self = serde_json::from_str(&content)
            .map_err(|e| WmlError::json(format!("reading instances '{}'", path.display()), e))?;
        reg.ensure_ids();
        Ok(reg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| WmlError::json("serializing instances", e))?;
        fs::write(path, content).map_err(|e| WmlError::io_path(path, e))?;
        Ok(())
    }

    /// Backfills missing numeric IDs for legacy entries and keeps `next_id` strictly above max ID.
    pub fn ensure_ids(&mut self) {
        let mut max_id = self.instances.values().map(|i| i.id).max().unwrap_or(0);
        if self.next_id <= max_id {
            self.next_id = max_id + 1;
        }
        for inst in self.instances.values_mut() {
            if inst.id == 0 {
                max_id += 1;
                inst.id = max_id;
                if self.next_id <= max_id {
                    self.next_id = max_id + 1;
                }
            }
        }
    }

    pub fn allocate_id(&mut self) -> u32 {
        self.ensure_ids();
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// Resolves an instance by exact name, custom alias, or numeric ID.
    pub fn resolve(&self, query: &str) -> Result<&Instance> {
        let q = query.trim();
        if let Some(inst) = self.instances.get(q) {
            return Ok(inst);
        }
        if let Some(inst) = self
            .instances
            .values()
            .find(|i| i.aliases.iter().any(|a| a == q))
        {
            return Ok(inst);
        }
        if let Ok(num_id) = q.parse::<u32>() {
            if num_id > 0 {
                if let Some(inst) = self.instances.values().find(|i| i.id == num_id) {
                    return Ok(inst);
                }
            }
        }
        Err(WmlError::InstanceNotFound {
            name: query.to_string(),
        })
    }

    /// Resolves a mutable instance reference by exact name, custom alias, or numeric ID.
    pub fn resolve_mut(&mut self, query: &str) -> Result<&mut Instance> {
        let key = self.resolve(query)?.name.clone();
        self.get_mut(&key)
    }

    pub fn get(&self, name: &str) -> Result<&Instance> {
        self.instances
            .get(name)
            .ok_or_else(|| WmlError::InstanceNotFound {
                name: name.to_string(),
            })
    }

    pub fn get_mut(&mut self, name: &str) -> Result<&mut Instance> {
        self.instances
            .get_mut(name)
            .ok_or_else(|| WmlError::InstanceNotFound {
                name: name.to_string(),
            })
    }

    pub fn upsert(&mut self, mut instance: Instance) -> Instance {
        if instance.id == 0 {
            instance.id = self
                .instances
                .get(&instance.name)
                .map(|existing| existing.id)
                .filter(|&id| id > 0)
                .unwrap_or_else(|| self.allocate_id());
        } else if self.next_id <= instance.id {
            self.next_id = instance.id + 1;
        }
        self.instances.insert(instance.name.clone(), instance.clone());
        instance
    }

    pub fn remove(&mut self, query: &str) -> Result<Instance> {
        let key = self.resolve(query)?.name.clone();
        self.instances
            .remove(&key)
            .ok_or_else(|| WmlError::InstanceNotFound {
                name: query.to_string(),
            })
    }

    /// Adds a validated, unique alias to an instance (resolved by name, alias, or ID).
    pub fn add_alias(&mut self, target: &str, alias: &str) -> Result<String> {
        let alias = alias.trim();
        validate_alias(alias)?;
        let owner_name = self.resolve(target)?.name.clone();

        if self.instances.contains_key(alias) {
            return Err(WmlError::Config(format!(
                "Alias '{alias}' conflicts with an existing instance name"
            )));
        }
        if let Some(other) = self
            .instances
            .values()
            .find(|i| i.name != owner_name && i.aliases.iter().any(|a| a == alias))
        {
            return Err(WmlError::Config(format!(
                "Alias '{alias}' is already assigned to instance '{}' (ID {})",
                other.name, other.id
            )));
        }

        let inst = self.get_mut(&owner_name)?;
        if !inst.aliases.iter().any(|a| a == alias) {
            inst.aliases.push(alias.to_string());
        }
        Ok(owner_name)
    }

    /// Removes an alias from whichever instance owns it, returning that instance's name.
    pub fn remove_alias(&mut self, alias: &str) -> Result<String> {
        let alias = alias.trim();
        for inst in self.instances.values_mut() {
            let before = inst.aliases.len();
            inst.aliases.retain(|a| a != alias);
            if inst.aliases.len() != before {
                return Ok(inst.name.clone());
            }
        }
        Err(WmlError::Config(format!("Alias '{alias}' not found")))
    }

    /// Returns all instances sorted stably by numeric ID.
    pub fn list_by_id(&self) -> Vec<&Instance> {
        let mut list: Vec<&Instance> = self.instances.values().collect();
        list.sort_by_key(|i| (i.id, i.name.as_str()));
        list
    }
}

/// Validates a custom instance alias so it never collides with numeric IDs or built-in commands.
pub fn validate_alias(alias: &str) -> Result<()> {
    let trimmed = alias.trim();
    if trimmed.is_empty() {
        return Err(WmlError::Config("Alias cannot be empty".into()));
    }
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(WmlError::Config(format!(
            "Alias '{trimmed}' cannot be purely numeric (numeric values are reserved for instance IDs)"
        )));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(WmlError::Config(format!(
            "Alias '{trimmed}' cannot contain whitespace or control characters"
        )));
    }
    if crate::cli::is_reserved_command_name(trimmed) {
        return Err(WmlError::Config(format!(
            "Alias '{trimmed}' is a reserved WML command name; choose another alias"
        )));
    }
    Ok(())
}

/// Validates an instance name so it is safe on Windows, Linux, and macOS filesystems.
pub fn validate_instance_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(WmlError::InvalidInstanceName {
            name: name.to_string(),
            reason: "name cannot be empty".into(),
        });
    }
    if trimmed == "." || trimmed == ".." {
        return Err(WmlError::InvalidInstanceName {
            name: name.to_string(),
            reason: "name cannot be '.' or '..'".into(),
        });
    }
    const FORBIDDEN: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];
    if trimmed.chars().any(|c| c.is_control() || FORBIDDEN.contains(&c)) {
        return Err(WmlError::InvalidInstanceName {
            name: name.to_string(),
            reason: "contains forbidden filesystem characters".into(),
        });
    }
    Ok(())
}

/// Fetches a vanilla Minecraft `VersionMetadata` from the manifest and ensures its client JAR,
/// log4j config, libraries, natives, and assets are downloaded and verified.
pub async fn fetch_vanilla_metadata(
    mc_version: &str,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<(String, VersionMetadata)> {
    let manifest = VersionManifest::fetch(downloader, mirror).await?;
    let entry = manifest.find(mc_version)?;
    let url = mirror.rewrite_mojang_url(&entry.url);
    let raw = match downloader.get_text(&url).await {
        Ok(text) => text,
        Err(_) if url != entry.url => downloader.get_text(&entry.url).await?,
        Err(e) => return Err(e),
    };
    let meta: VersionMetadata = serde_json::from_str(&raw)
        .map_err(|e| WmlError::json(format!("parsing vanilla metadata for '{}'", entry.id), e))?;
    Ok((entry.id.clone(), meta))
}

/// Downloads and verifies client JAR, logging config, libraries, natives, and assets
/// for an assembled (vanilla or merged loader) `VersionMetadata`.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_version_files(
    version: &VersionMetadata,
    minecraft_version: &str,
    instance_name: &str,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    reporter: &crate::ui::StepReporter,
) -> Result<()> {
    let inst_dir = paths.version_dir(instance_name);
    fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;

    // Save resolved version.json.
    version.save_file(&inst_dir.join("version.json"))?;

    // Ensure vanilla client JAR (normally already cached from earlier step).
    if let Some(client_dl) = version.downloads.as_ref().and_then(|d| d.client.as_ref()) {
        let client_jar = inst_dir.join(format!("{minecraft_version}.jar"));
        let primary = mirror.rewrite_mojang_url(&client_dl.url);
        let mut urls = vec![primary.clone()];
        if primary != client_dl.url {
            urls.push(client_dl.url.clone());
        }
        info!(version = %minecraft_version, "ensuring Minecraft client JAR");
        downloader
            .download_file(&DownloadTask {
                urls,
                dest: client_jar,
                checksum: client_dl.sha1.clone().map(Checksum::Sha1),
                label: format!("client-{minecraft_version}.jar"),
            })
            .await?;
    }

    // Download client log4j config if present.
    if let Some(log_client) = version.logging.as_ref().and_then(|l| l.client.as_ref()) {
        let log_cfg_dir = paths.asset_log_configs_dir();
        let dest = log_cfg_dir.join(&log_client.file.id);
        let primary = mirror.rewrite_mojang_url(&log_client.file.url);
        let mut urls = vec![primary.clone()];
        if primary != log_client.file.url {
            urls.push(log_client.file.url.clone());
        }
        downloader
            .download_file(&DownloadTask {
                urls,
                dest,
                checksum: Some(Checksum::Sha1(log_client.file.sha1.clone())),
                label: format!("log-config:{}", log_client.file.id),
            })
            .await?;
    }

    let zh = crate::i18n::is_zh();

    // Step: Resolve & download libraries for this OS/arch.
    let rule_ctx = RuleContext::current();
    let resolved = resolve_libraries(version, &paths.libraries_dir(), &rule_ctx, mirror)?;
    reporter.next_step(&if zh {
        format!("下载依赖库 ({} 个文件)", resolved.download_tasks.len())
    } else {
        format!(
            "Downloading libraries ({} files)",
            resolved.download_tasks.len()
        )
    });
    info!(count = resolved.download_tasks.len(), "ensuring libraries");
    let lib_stats = downloader
        .download_many(
            crate::i18n::tr("Downloading libraries", "下载依赖库"),
            resolved.download_tasks,
            reporter,
        )
        .await?;
    reporter.ok(&lib_stats.format_summary(crate::i18n::tr("Libraries", "依赖库")));

    // Step: Extract version-specific native shared libraries.
    reporter.next_step(crate::i18n::tr(
        "Extracting native libraries",
        "解压原生运行库 (natives)",
    ));
    let natives_dir = inst_dir.join("natives");
    let spin = reporter.spinner(crate::i18n::tr(
        "Unpacking native shared libraries...",
        "正在解压原生动态库...",
    ));
    let extracted_res = extract_natives(&resolved.native_jars, &natives_dir);
    spin.finish_and_clear();
    let extracted = extracted_res?;
    info!(extracted, dir = %natives_dir.display(), "extracted native libraries");
    if extracted > 0 {
        reporter.ok(&if zh {
            format!("已解压 {extracted} 个原生库文件至 {}", natives_dir.display())
        } else {
            format!(
                "Extracted {extracted} native files to {}",
                natives_dir.display()
            )
        });
    } else {
        reporter.ok(crate::i18n::tr(
            "No separate native binaries required on this platform",
            "当前平台无需额外解压原生库文件",
        ));
    }

    // Step: Download assets + handle legacy/pre-1.6 virtual/resources mapping.
    reporter.next_step(crate::i18n::tr(
        "Downloading game assets",
        "下载游戏资源文件 (assets)",
    ));
    ensure_assets(version, paths, game_dir, downloader, mirror, reporter).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_instance_names_cross_platform() {
        assert!(validate_instance_name("vanilla-1.21.4").is_ok());
        assert!(validate_instance_name("my_pack 2").is_ok());
        assert!(validate_instance_name("").is_err());
        assert!(validate_instance_name("..").is_err());
        assert!(validate_instance_name("bad/name").is_err());
        assert!(validate_instance_name("bad:name").is_err());
    }
}
