use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::config::{atomic_write_str, StoragePaths};
use crate::download::{Checksum, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::events::{params_from, EventSink, EventSinkExt, StageTracker};
use crate::minecraft::assets::ensure_assets;
use crate::minecraft::libraries::{extract_natives, resolve_libraries};
use crate::minecraft::manifest::VersionManifest;
use crate::minecraft::rules::RuleContext;
use crate::minecraft::version::VersionMetadata;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    #[default]
    Vanilla,
    Fabric,
    Quilt,
    Forge,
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
    pub java: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_mb: Option<u32>,
}

pub const INSTANCES_SCHEMA_VERSION: u32 = 1;

fn default_instances_schema_version() -> u32 {
    INSTANCES_SCHEMA_VERSION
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

    pub fn instance_config_path(&self, paths: &StoragePaths) -> PathBuf {
        self.instance_dir(paths).join("instance.toml")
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceRegistry {
    #[serde(default = "default_instances_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub instances: BTreeMap<String, Instance>,
}

impl Default for InstanceRegistry {
    fn default() -> Self {
        Self {
            schema_version: INSTANCES_SCHEMA_VERSION,
            instances: BTreeMap::new(),
        }
    }
}

impl InstanceRegistry {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut reg: Self = serde_json::from_str(&content)
            .map_err(|e| WmlError::json(format!("reading instances '{}'", path.display()), e))?;
        if reg.schema_version == 0 {
            reg.schema_version = INSTANCES_SCHEMA_VERSION;
        }
        reg.ensure_ids();
        Ok(reg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.schema_version = INSTANCES_SCHEMA_VERSION;
        let content = serde_json::to_string_pretty(&copy)
            .map_err(|e| WmlError::json("serializing instances", e))?;
        atomic_write_str(path, &content)
    }

    /// Returns the smallest positive integer ID (`1, 2, 3, ...`) not currently used by any instance.
    pub fn next_available_id(&self) -> u32 {
        let used: BTreeSet<u32> = self
            .instances
            .values()
            .map(|i| i.id)
            .filter(|&id| id > 0)
            .collect();
        let mut candidate = 1u32;
        while used.contains(&candidate) {
            candidate += 1;
        }
        candidate
    }

    /// Backfills missing numeric IDs (`id == 0`) for legacy entries without ever altering existing IDs.
    pub fn ensure_ids(&mut self) {
        let mut used: BTreeSet<u32> = self
            .instances
            .values()
            .map(|i| i.id)
            .filter(|&id| id > 0)
            .collect();
        for inst in self.instances.values_mut() {
            if inst.id == 0 {
                let mut candidate = 1u32;
                while used.contains(&candidate) {
                    candidate += 1;
                }
                inst.id = candidate;
                used.insert(candidate);
            }
        }
    }

    /// Allocates the smallest positive integer ID not currently occupied by any instance.
    pub fn allocate_id(&mut self) -> u32 {
        self.ensure_ids();
        self.next_available_id()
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

const RESERVED_COMMAND_NAMES: &[&str] = &[
    "inst", "i", "auth", "a", "cfg", "c", "java", "j", "log", "lg", "tools", "t", "help",
    "default", "latest",
];

pub fn is_reserved_alias_name(token: &str) -> bool {
    RESERVED_COMMAND_NAMES
        .iter()
        .any(|cmd| cmd.eq_ignore_ascii_case(token))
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
    if is_reserved_alias_name(trimmed) {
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
/// Fast launch-time check & repair of client JAR, libraries, natives, and assets.
/// Skips redundant download batches & progress popups when all files are already intact locally,
/// while still repairing any missing or size-mismatched files automatically.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_version_files(
    version: &VersionMetadata,
    minecraft_version: &str,
    instance_name: &str,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<()> {
    let inst_dir = paths.version_dir(instance_name);
    fs::create_dir_all(&inst_dir).map_err(|e| WmlError::io_path(&inst_dir, e))?;

    let version_json = inst_dir.join("version.json");
    if !version_json.is_file() {
        version.save_file(&version_json)?;
    }

    // 1. Client JAR (only download if missing or size mismatch)
    if let Some(client_dl) = version.downloads.as_ref().and_then(|d| d.client.as_ref()) {
        let client_jar = inst_dir.join(format!("{minecraft_version}.jar"));
        let intact = client_jar.is_file()
            && client_dl
                .size
                .map(|sz| fs::metadata(&client_jar).map(|m| m.len()).unwrap_or(0) == sz)
                .unwrap_or(true);
        if !intact {
            let primary = mirror.rewrite_mojang_url(&client_dl.url);
            let mut urls = vec![primary.clone()];
            if primary != client_dl.url {
                urls.push(client_dl.url.clone());
            }
            info!(version = %minecraft_version, "repairing missing Minecraft client JAR");
            downloader
                .download_file(&DownloadTask {
                    urls,
                    dest: client_jar,
                    checksum: client_dl.sha1.clone().map(Checksum::Sha1),
                    label: format!("client-{minecraft_version}.jar"),
                    expected_size: client_dl.size,
                })
                .await?;
        }
    }

    // 2. Client log4j config (only download if missing or size mismatch)
    if let Some(log_client) = version.logging.as_ref().and_then(|l| l.client.as_ref()) {
        let log_cfg_dir = paths.asset_log_configs_dir();
        let dest = log_cfg_dir.join(&log_client.file.id);
        let intact = dest.is_file()
            && (log_client.file.size == 0
                || fs::metadata(&dest).map(|m| m.len()).unwrap_or(0) == log_client.file.size);
        if !intact {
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
                    expected_size: (log_client.file.size > 0).then_some(log_client.file.size),
                })
                .await?;
        }
    }

    // 3. Libraries (only download missing / size-mismatched JARs)
    let rule_ctx = RuleContext::current();
    let resolved = resolve_libraries(version, &paths.libraries_dir(), &rule_ctx, mirror)?;
    let missing_libs: Vec<DownloadTask> = resolved
        .download_tasks
        .into_iter()
        .filter(|task| {
            if !task.dest.is_file() {
                return true;
            }
            if let Some(sz) = task.expected_size {
                fs::metadata(&task.dest).map(|m| m.len()).unwrap_or(0) != sz
            } else {
                false
            }
        })
        .collect();
    if !missing_libs.is_empty() {
        info!(count = missing_libs.len(), "downloading missing libraries before launch");
        sink.stage_with(
            0,
            0,
            "download_libraries",
            params_from([("count", missing_libs.len().to_string())]),
        );
        let _lib_stats = downloader
            .download_many("download_libraries", missing_libs, sink)
            .await?;
    }

    // 4. Extract natives if native jars exist and natives dir is missing/empty
    let natives_dir = inst_dir.join("natives");
    let natives_empty = !natives_dir.is_dir()
        || fs::read_dir(&natives_dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(true);
    if !resolved.native_jars.is_empty() && natives_empty {
        let extracted = extract_natives(&resolved.native_jars, &natives_dir)?;
        info!(extracted, dir = %natives_dir.display(), "extracted native libraries");
    }

    // 5. Fast asset verification (only downloads genuinely missing objects)
    crate::minecraft::assets::ensure_assets_fast(version, paths, game_dir, downloader, mirror, sink)
        .await?;

    Ok(())
}

/// Same as [`ensure_version_files`], advancing a shared [`StageTracker`] so nested workflows
/// emit strictly monotonic stage numbers.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_version_files_with_stages(
    version: &VersionMetadata,
    minecraft_version: &str,
    instance_name: &str,
    paths: &StoragePaths,
    game_dir: &Path,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
    stages: &StageTracker,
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
                expected_size: client_dl.size,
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
                expected_size: (log_client.file.size > 0).then_some(log_client.file.size),
            })
            .await?;
    }

    // Step: Resolve & download libraries for this OS/arch.
    let rule_ctx = RuleContext::current();
    let resolved = resolve_libraries(version, &paths.libraries_dir(), &rule_ctx, mirror)?;
    stages.next_with(
        sink,
        "download_libraries",
        params_from([("count", resolved.download_tasks.len().to_string())]),
    );
    info!(count = resolved.download_tasks.len(), "ensuring libraries");
    let _lib_stats = downloader
        .download_many("download_libraries", resolved.download_tasks, sink)
        .await?;

    // Step: Extract version-specific native shared libraries.
    stages.next(sink, "extract_natives");
    let natives_dir = inst_dir.join("natives");
    let extracted = extract_natives(&resolved.native_jars, &natives_dir)?;
    info!(extracted, dir = %natives_dir.display(), "extracted native libraries");
    sink.completed(
        "extracted_natives",
        params_from([
            ("count", extracted.to_string()),
            ("path", natives_dir.display().to_string()),
        ]),
    );

    // Step: Download assets + handle legacy/pre-1.6 virtual/resources mapping.
    stages.next(sink, "download_assets");
    ensure_assets(version, paths, game_dir, downloader, mirror, sink).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_instance(name: &str, id: u32) -> Instance {
        Instance {
            id,
            name: name.to_string(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "1.21.4".to_string(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: "1.21.4".to_string(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        }
    }

    #[test]
    fn validates_instance_names_cross_platform() {
        assert!(validate_instance_name("vanilla-1.21.4").is_ok());
        assert!(validate_instance_name("my_pack 2").is_ok());
        assert!(validate_instance_name("").is_err());
        assert!(validate_instance_name("..").is_err());
        assert!(validate_instance_name("bad/name").is_err());
        assert!(validate_instance_name("bad:name").is_err());
    }

    #[test]
    fn reuses_freed_ids_without_modifying_existing_ids() {
        let mut reg = InstanceRegistry::default();
        assert_eq!(reg.upsert(sample_instance("a", 0)).id, 1);
        assert_eq!(reg.upsert(sample_instance("b", 0)).id, 2);
        assert_eq!(reg.upsert(sample_instance("c", 0)).id, 3);

        // Removing ID 2 must leave 1 and 3 untouched, and next allocation reuses 2.
        reg.remove("2").unwrap();
        assert_eq!(reg.get("a").unwrap().id, 1);
        assert_eq!(reg.get("c").unwrap().id, 3);
        assert_eq!(reg.upsert(sample_instance("d", 0)).id, 2);
        assert_eq!(reg.get("a").unwrap().id, 1);
        assert_eq!(reg.get("c").unwrap().id, 3);

        // Removing 1 and 3 leaves d at 2; new installs fill 1 then 3 then 4.
        reg.remove("a").unwrap();
        reg.remove("c").unwrap();
        assert_eq!(reg.get("d").unwrap().id, 2);
        assert_eq!(reg.upsert(sample_instance("e", 0)).id, 1);
        assert_eq!(reg.upsert(sample_instance("f", 0)).id, 3);
        assert_eq!(reg.upsert(sample_instance("g", 0)).id, 4);
        assert_eq!(reg.get("d").unwrap().id, 2);

        // Updating an existing instance with id=0 keeps its existing ID.
        assert_eq!(reg.upsert(sample_instance("f", 0)).id, 3);

        // Removing all instances resets next allocated ID to 1.
        for name in ["d", "e", "f", "g"] {
            reg.remove(name).unwrap();
        }
        assert_eq!(reg.upsert(sample_instance("fresh", 0)).id, 1);
    }

    #[test]
    fn omits_next_id_on_save_and_loads_legacy_json_preserving_ids() {
        let legacy_json = r#"{
          "schema_version": 1,
          "next_id": 99,
          "instances": {
            "two": {
              "id": 2,
              "name": "two",
              "state": "ready",
              "minecraft_version": "1.21.4",
              "loader": "vanilla",
              "version_id": "1.21.4",
              "isolated": true,
              "created_at": "2026-01-01T00:00:00Z"
            },
            "five": {
              "id": 5,
              "name": "five",
              "state": "ready",
              "minecraft_version": "1.21.4",
              "loader": "vanilla",
              "version_id": "1.21.4",
              "isolated": true,
              "created_at": "2026-01-01T00:00:00Z"
            },
            "legacy_zero": {
              "id": 0,
              "name": "legacy_zero",
              "state": "ready",
              "minecraft_version": "1.21.4",
              "loader": "vanilla",
              "version_id": "1.21.4",
              "isolated": true,
              "created_at": "2026-01-01T00:00:00Z"
            }
          }
        }"#;

        let dir = std::env::temp_dir().join(format!(
            "wml-instance-id-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("instances.json");
        fs::write(&file, legacy_json).unwrap();

        let mut reg = InstanceRegistry::load(&file).unwrap();
        // Existing IDs 2 and 5 must never change; legacy id=0 backfills to smallest free ID (1).
        assert_eq!(reg.get("two").unwrap().id, 2);
        assert_eq!(reg.get("five").unwrap().id, 5);
        assert_eq!(reg.get("legacy_zero").unwrap().id, 1);

        // Next allocations fill 3, then 4, then 6.
        assert_eq!(reg.upsert(sample_instance("n1", 0)).id, 3);
        assert_eq!(reg.upsert(sample_instance("n2", 0)).id, 4);
        assert_eq!(reg.upsert(sample_instance("n3", 0)).id, 6);

        reg.save(&file).unwrap();
        let saved = fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("next_id"));

        let _ = fs::remove_dir_all(&dir);
    }
}
