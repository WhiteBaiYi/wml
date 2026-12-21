use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha512};

use crate::config::atomic_write_str;
use crate::download::{Checksum, DownloadTask, Downloader};
use crate::error::{Result, WmlError};
use crate::events::EventSink;
use crate::minecraft::{Instance, LoaderKind};

pub const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";
pub const MODS_META_SCHEMA_VERSION: u32 = 1;

fn default_mods_schema_version() -> u32 {
    MODS_META_SCHEMA_VERSION
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ModSource {
    Modrinth,
    #[default]
    Local,
}

impl fmt::Display for ModSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Modrinth => write!(f, "modrinth"),
            Self::Local => write!(f, "local"),
        }
    }
}

/// Persistent metadata record stored in `<instance_dir>/mods-meta.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModMetaEntry {
    /// Base JAR filename without `.disabled` suffix (e.g. `sodium-fabric-0.6.0.jar`).
    pub filename: String,
    #[serde(default)]
    pub source: ModSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_number: Option<String>,
    pub sha512: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModsMetadata {
    #[serde(default = "default_mods_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub mods: Vec<ModMetaEntry>,
}

impl Default for ModsMetadata {
    fn default() -> Self {
        Self {
            schema_version: MODS_META_SCHEMA_VERSION,
            mods: Vec::new(),
        }
    }
}

impl ModsMetadata {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut parsed: Self = serde_json::from_str(&raw)
            .map_err(|e| WmlError::json(format!("reading mods metadata '{}'", path.display()), e))?;
        if parsed.schema_version == 0 {
            parsed.schema_version = MODS_META_SCHEMA_VERSION;
        }
        Ok(parsed)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.schema_version = MODS_META_SCHEMA_VERSION;
        copy.mods.sort_by(|a, b| a.filename.cmp(&b.filename));
        let raw = serde_json::to_string_pretty(&copy)
            .map_err(|e| WmlError::json("serializing mods metadata", e))?;
        atomic_write_str(path, &raw)
    }

    pub fn upsert(&mut self, entry: ModMetaEntry) {
        if let Some(existing) = self.mods.iter_mut().find(|m| {
            m.filename.eq_ignore_ascii_case(&entry.filename)
                || (!entry.sha512.is_empty() && m.sha512.eq_ignore_ascii_case(&entry.sha512))
                || (entry.project_id.is_some() && m.project_id == entry.project_id)
        }) {
            *existing = entry;
        } else {
            self.mods.push(entry);
        }
    }

    pub fn remove_by_filename(&mut self, base_filename: &str) {
        self.mods
            .retain(|m| !m.filename.eq_ignore_ascii_case(base_filename));
    }

    pub fn find_by_filename(&self, base_filename: &str) -> Option<&ModMetaEntry> {
        self.mods
            .iter()
            .find(|m| m.filename.eq_ignore_ascii_case(base_filename))
    }

    pub fn has_project_id(&self, project_id: &str) -> bool {
        self.mods
            .iter()
            .any(|m| m.project_id.as_deref() == Some(project_id))
    }
}

/// Live view of a mod file present in `<game_dir>/mods/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledMod {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_number: Option<String>,
    pub enabled: bool,
    pub source: ModSource,
    /// Actual filename on disk (may end with `.jar.disabled`).
    pub filename: String,
    /// Normalized filename without `.disabled`.
    pub base_filename: String,
    pub sha512: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModSearchResult {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModSearchPage {
    pub total_hits: usize,
    pub offset: usize,
    pub limit: usize,
    pub hits: Vec<ModSearchResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModUpdateStatus {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub current_version: String,
    pub latest_version: String,
    pub old_filename: String,
    pub new_filename: String,
    pub update_available: bool,
    pub updated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledModReport {
    #[serde(flatten)]
    pub entry: InstalledMod,
    pub is_dependency: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModInstallFailure {
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModDependencyFailure {
    pub dependency: String,
    pub required_by: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddModOutcome {
    pub installed: Vec<InstalledModReport>,
    pub skipped_existing: Vec<String>,
    pub failed_targets: Vec<ModInstallFailure>,
    pub failed_dependencies: Vec<ModDependencyFailure>,
}

// ── Modrinth API v2 wire types ───────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ModrinthSearchResponse {
    #[serde(default)]
    hits: Vec<ModrinthSearchHit>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    total_hits: usize,
}

#[derive(Debug, Deserialize)]
struct ModrinthSearchHit {
    project_id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    icon_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModrinthProject {
    id: String,
    slug: String,
    title: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: String,
    #[serde(default)]
    pub files: Vec<ModrinthFile>,
    #[serde(default)]
    pub dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthFile {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub hashes: ModrinthHashes,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModrinthHashes {
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthDependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
}

impl ModrinthVersion {
    pub fn primary_file(&self) -> Option<&ModrinthFile> {
        self.files
            .iter()
            .find(|f| f.primary && f.filename.ends_with(".jar"))
            .or_else(|| self.files.iter().find(|f| f.primary))
            .or_else(|| self.files.iter().find(|f| f.filename.ends_with(".jar")))
            .or_else(|| self.files.first())
    }
}

/// Computes lowercase hex SHA-512 for a local file synchronously.
pub fn compute_file_sha512(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).map_err(|e| WmlError::io_path(path, e))?;
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| WmlError::io_path(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn modrinth_loader_slug(loader: LoaderKind) -> Option<&'static str> {
    match loader {
        LoaderKind::Vanilla => None,
        LoaderKind::Fabric => Some("fabric"),
        LoaderKind::Quilt => Some("quilt"),
        LoaderKind::Forge => Some("forge"),
        LoaderKind::NeoForge => Some("neoforge"),
    }
}

/// Lists all `.jar` and `.jar.disabled` mods currently on disk, merged with `mods-meta.json`.
pub fn list_installed_mods(mods_dir: &Path, meta_path: &Path) -> Result<Vec<InstalledMod>> {
    let meta = ModsMetadata::load(meta_path)?;
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in fs::read_dir(mods_dir).map_err(|e| WmlError::io_path(mods_dir, e))? {
        let entry = entry.map_err(|e| WmlError::io_path(mods_dir, e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        let (enabled, base_filename) = if lower.ends_with(".jar") {
            (true, fname.clone())
        } else if lower.ends_with(".jar.disabled") {
            let trimmed_len = fname.len() - ".disabled".len();
            (false, fname[..trimmed_len].to_string())
        } else {
            continue;
        };

        let meta_rec = meta.find_by_filename(&base_filename);
        let sha512 = match meta_rec {
            Some(r) if !r.sha512.is_empty() => r.sha512.clone(),
            _ => compute_file_sha512(&path)?,
        };
        let display_name = meta_rec
            .and_then(|r| r.name.clone().or_else(|| r.slug.clone()))
            .unwrap_or_else(|| base_filename.trim_end_matches(".jar").to_string());

        out.push(InstalledMod {
            name: display_name,
            slug: meta_rec.and_then(|r| r.slug.clone()),
            project_id: meta_rec.and_then(|r| r.project_id.clone()),
            version_id: meta_rec.and_then(|r| r.version_id.clone()),
            version_number: meta_rec.and_then(|r| r.version_number.clone()),
            enabled,
            source: meta_rec.map(|r| r.source).unwrap_or(ModSource::Local),
            filename: fname,
            base_filename,
            sha512,
            path,
        });
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.base_filename.cmp(&b.base_filename))
    });
    Ok(out)
}

/// Identifies any manually placed or untracked `.jar` files in `mods/` via Modrinth's
/// batch SHA-512 lookup (`POST /v2/version_files`) and atomically updates `mods-meta.json`.
pub async fn identify_untracked_mods(
    mods_dir: &Path,
    meta_path: &Path,
    downloader: &Downloader,
) -> Result<Vec<InstalledMod>> {
    let mut meta = ModsMetadata::load(meta_path)?;
    let current = list_installed_mods(mods_dir, meta_path)?;
    if current.is_empty() {
        return Ok(current);
    }

    // Prune metadata entries whose files no longer exist on disk
    let present_bases: HashSet<String> = current
        .iter()
        .map(|m| m.base_filename.to_ascii_lowercase())
        .collect();
    let before_len = meta.mods.len();
    meta.mods
        .retain(|m| present_bases.contains(&m.filename.to_ascii_lowercase()));
    let mut dirty = meta.mods.len() != before_len;

    // Collect hashes for mods that aren't yet recognized as Modrinth entries
    let mut unknown_hashes = Vec::new();
    let mut by_hash: HashMap<String, &InstalledMod> = HashMap::new();
    for m in &current {
        let already_known = meta
            .find_by_filename(&m.base_filename)
            .map(|r| r.source == ModSource::Modrinth && r.project_id.is_some())
            .unwrap_or(false);
        if !already_known {
            unknown_hashes.push(m.sha512.clone());
            by_hash.insert(m.sha512.to_ascii_lowercase(), m);
        }
    }

    if !unknown_hashes.is_empty() {
        let lookup_url = format!("{MODRINTH_API_BASE}/version_files");
        let payload = json!({
            "hashes": unknown_hashes,
            "algorithm": "sha512",
        });
        let matched: HashMap<String, ModrinthVersion> =
            downloader.post_json(&lookup_url, &payload).await?;

        // Fetch project slugs/titles for all matched project IDs in one batch
        let project_ids: Vec<String> = matched
            .values()
            .map(|v| v.project_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut projects_map: HashMap<String, ModrinthProject> = HashMap::new();
        if !project_ids.is_empty() {
            let ids_json = serde_json::to_string(&project_ids)
                .map_err(|e| WmlError::json("serializing project ids", e))?;
            let projects_url = format!("{MODRINTH_API_BASE}/projects");
            if let Ok(list) = downloader
                .get_json_query::<_, Vec<ModrinthProject>>(&projects_url, &[("ids", ids_json)])
                .await
            {
                for p in list {
                    projects_map.insert(p.id.clone(), p);
                }
            }
        }

        for (hash_lower, m) in &by_hash {
            if let Some(ver) = matched
                .get(hash_lower)
                .or_else(|| matched.get(&m.sha512))
            {
                let proj = projects_map.get(&ver.project_id);
                let pf = ver.primary_file();
                meta.upsert(ModMetaEntry {
                    filename: m.base_filename.clone(),
                    source: ModSource::Modrinth,
                    project_id: Some(ver.project_id.clone()),
                    slug: proj.map(|p| p.slug.clone()),
                    name: proj.map(|p| p.title.clone()),
                    version_id: Some(ver.id.clone()),
                    version_number: Some(ver.version_number.clone()),
                    sha512: m.sha512.clone(),
                    sha1: pf.and_then(|f| f.hashes.sha1.clone()),
                    download_url: pf.map(|f| f.url.clone()),
                    file_size: pf.and_then(|f| f.size).or_else(|| fs::metadata(&m.path).ok().map(|md| md.len())),
                });
                dirty = true;
            } else if meta.find_by_filename(&m.base_filename).is_none() {
                meta.upsert(ModMetaEntry {
                    filename: m.base_filename.clone(),
                    source: ModSource::Local,
                    project_id: None,
                    slug: None,
                    name: None,
                    version_id: None,
                    version_number: None,
                    sha512: m.sha512.clone(),
                    sha1: None,
                    download_url: None,
                    file_size: fs::metadata(&m.path).ok().map(|md| md.len()),
                });
                dirty = true;
            }
        }
    }

    if dirty {
        meta.save(meta_path)?;
    }

    list_installed_mods(mods_dir, meta_path)
}

/// Searches Modrinth API v2 with pagination (`offset` + `limit`), returning total hits and page items.
pub async fn search_modrinth_mods_page(
    query: &str,
    mc_version: &str,
    loader: LoaderKind,
    offset: usize,
    limit: usize,
    downloader: &Downloader,
) -> Result<ModSearchPage> {
    let mut facets: Vec<Vec<String>> = vec![
        vec!["project_type:mod".to_string()],
        vec![format!("versions:{mc_version}")],
    ];
    if let Some(loader_slug) = modrinth_loader_slug(loader) {
        facets.push(vec![format!("categories:{loader_slug}")]);
    }
    let facets_json =
        serde_json::to_string(&facets).map_err(|e| WmlError::json("serializing search facets", e))?;
    let eff_limit = limit.clamp(1, 100);
    let limit_str = eff_limit.to_string();
    let offset_str = offset.to_string();

    let url = format!("{MODRINTH_API_BASE}/search");
    let index = if query.trim().is_empty() {
        "downloads"
    } else {
        "relevance"
    };
    let resp: ModrinthSearchResponse = downloader
        .get_json_query(
            &url,
            &[
                ("query", query),
                ("index", index),
                ("limit", limit_str.as_str()),
                ("offset", offset_str.as_str()),
                ("facets", facets_json.as_str()),
            ],
        )
        .await?;

    let hits: Vec<ModSearchResult> = resp
        .hits
        .into_iter()
        .map(|h| ModSearchResult {
            project_id: h.project_id,
            slug: h.slug,
            title: h.title,
            description: h.description,
            downloads: h.downloads,
            categories: h.categories,
            icon_url: h.icon_url.filter(|u| !u.trim().is_empty()),
        })
        .collect();
    let total_hits = resp.total_hits.max(offset + hits.len());

    Ok(ModSearchPage {
        total_hits,
        offset: resp.offset,
        limit: if resp.limit > 0 { resp.limit } else { eff_limit },
        hits,
    })
}

/// Searches Modrinth API v2 for mods compatible with the instance's Minecraft version and loader.
pub async fn search_modrinth_mods(
    query: &str,
    mc_version: &str,
    loader: LoaderKind,
    limit: usize,
    downloader: &Downloader,
) -> Result<Vec<ModSearchResult>> {
    let page = search_modrinth_mods_page(query, mc_version, loader, 0, limit, downloader).await?;
    Ok(page.hits)
}

/// Checks whether a `wml inst edit mods add <target>` target refers to a local `.jar` file.
pub fn is_local_jar_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return false;
    }
    let p = Path::new(trimmed);
    if p.is_file() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with(".jar") || trimmed.contains('/') || trimmed.contains('\\')
}

/// Adds a single mod (delegates to `add_mods`).
#[allow(clippy::too_many_arguments)]
pub async fn add_mod(
    target: &str,
    instance: &Instance,
    mods_dir: &Path,
    meta_path: &Path,
    install_deps: bool,
    downloader: &Downloader,
    sink: &dyn EventSink,
) -> Result<AddModOutcome> {
    add_mods(
        &[target.to_string()],
        instance,
        mods_dir,
        meta_path,
        install_deps,
        downloader,
        sink,
    )
    .await
}

/// Adds one or more mods (local `.jar` paths and/or Modrinth slugs/project IDs) in a single batch,
/// tracking required dependencies and clearly reporting installed, skipped, and failed items.
#[allow(clippy::too_many_arguments)]
pub async fn add_mods(
    targets: &[String],
    instance: &Instance,
    mods_dir: &Path,
    meta_path: &Path,
    install_deps: bool,
    downloader: &Downloader,
    sink: &dyn EventSink,
) -> Result<AddModOutcome> {
    fs::create_dir_all(mods_dir).map_err(|e| WmlError::io_path(mods_dir, e))?;
    let mut meta = ModsMetadata::load(meta_path)?;

    let mut visited: HashSet<String> = HashSet::new();
    let mut planned: Vec<(ModrinthProject, ModrinthVersion, ModrinthFile, Option<String>)> =
        Vec::new();
    let mut local_installed: Vec<String> = Vec::new();
    let mut skipped_existing: Vec<String> = Vec::new();
    let mut failed_targets: Vec<ModInstallFailure> = Vec::new();
    let mut failed_dependencies: Vec<ModDependencyFailure> = Vec::new();

    for raw_target in targets {
        let target = raw_target.trim();
        if target.is_empty() {
            continue;
        }

        if is_local_jar_target(target) {
            let src = Path::new(target);
            if !src.is_file() {
                failed_targets.push(ModInstallFailure {
                    target: target.to_string(),
                    reason: format!("Local mod file not found: '{}'", src.display()),
                });
                continue;
            }
            let Some(fname) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                failed_targets.push(ModInstallFailure {
                    target: target.to_string(),
                    reason: "Invalid local mod filename".into(),
                });
                continue;
            };
            if !fname.to_ascii_lowercase().ends_with(".jar") {
                failed_targets.push(ModInstallFailure {
                    target: target.to_string(),
                    reason: format!("Local mod file must be a .jar file: '{fname}'"),
                });
                continue;
            }

            let dest = mods_dir.join(&fname);
            if src.canonicalize().ok() != dest.canonicalize().ok() {
                if let Err(e) = fs::copy(src, &dest) {
                    failed_targets.push(ModInstallFailure {
                        target: target.to_string(),
                        reason: e.to_string(),
                    });
                    continue;
                }
            }
            let sha512 = compute_file_sha512(&dest)?;
            let file_size = fs::metadata(&dest).ok().map(|md| md.len());

            let mut entry = ModMetaEntry {
                filename: fname.clone(),
                source: ModSource::Local,
                project_id: None,
                slug: None,
                name: None,
                version_id: None,
                version_number: None,
                sha512: sha512.clone(),
                sha1: None,
                download_url: None,
                file_size,
            };
            let lookup_url = format!("{MODRINTH_API_BASE}/version_files");
            let payload = json!({ "hashes": [&sha512], "algorithm": "sha512" });
            if let Ok(matched) = downloader
                .post_json::<_, HashMap<String, ModrinthVersion>>(&lookup_url, &payload)
                .await
            {
                if let Some(ver) = matched.get(&sha512) {
                    let proj_url = format!("{MODRINTH_API_BASE}/project/{}", ver.project_id);
                    let proj = downloader.get_json::<ModrinthProject>(&proj_url).await.ok();
                    let pf = ver.primary_file();
                    entry.source = ModSource::Modrinth;
                    entry.project_id = Some(ver.project_id.clone());
                    entry.slug = proj.as_ref().map(|p| p.slug.clone());
                    entry.name = proj.as_ref().map(|p| p.title.clone());
                    entry.version_id = Some(ver.id.clone());
                    entry.version_number = Some(ver.version_number.clone());
                    entry.sha1 = pf.and_then(|f| f.hashes.sha1.clone());
                    entry.download_url = pf.map(|f| f.url.clone());
                    entry.file_size = pf.and_then(|f| f.size).or(file_size);
                }
            }
            meta.upsert(entry);
            local_installed.push(fname.to_ascii_lowercase());
            continue;
        }

        let Some(loader_slug) = modrinth_loader_slug(instance.loader) else {
            failed_targets.push(ModInstallFailure {
                target: target.to_string(),
                reason: format!(
                    "Instance '{}' is vanilla and does not support Modrinth loader mods.",
                    instance.name
                ),
            });
            continue;
        };

        if let Err(err) = resolve_modrinth_tree(
            target,
            None,
            None,
            &instance.minecraft_version,
            loader_slug,
            install_deps,
            &meta,
            &mut visited,
            &mut planned,
            &mut skipped_existing,
            &mut failed_dependencies,
            downloader,
        )
        .await
        {
            failed_targets.push(ModInstallFailure {
                target: target.to_string(),
                reason: err.to_string(),
            });
        }
    }

    let mut dep_by_filename: HashMap<String, Option<String>> = HashMap::new();
    for local_base in &local_installed {
        dep_by_filename.insert(local_base.clone(), None);
    }

    if !planned.is_empty() {
        let mut tasks = Vec::with_capacity(planned.len());
        for (_, _, file, _) in &planned {
            let dest = mods_dir.join(&file.filename);
            let checksum = file
                .hashes
                .sha512
                .clone()
                .map(Checksum::Sha512)
                .or_else(|| file.hashes.sha1.clone().map(Checksum::Sha1));
            tasks.push(DownloadTask {
                urls: vec![file.url.clone()],
                dest,
                checksum,
                label: file.filename.clone(),
                expected_size: file.size,
            });
        }

        let _stats = downloader.download_many("download_mods", tasks, sink).await?;

        for (proj, ver, file, required_by) in planned {
            let dest = mods_dir.join(&file.filename);
            let sha512 = match file.hashes.sha512 {
                Some(h) if !h.is_empty() => h,
                _ => compute_file_sha512(&dest)?,
            };
            let file_size = file.size.or_else(|| fs::metadata(&dest).ok().map(|md| md.len()));
            meta.upsert(ModMetaEntry {
                filename: file.filename.clone(),
                source: ModSource::Modrinth,
                project_id: Some(proj.id),
                slug: Some(proj.slug),
                name: Some(proj.title),
                version_id: Some(ver.id),
                version_number: Some(ver.version_number),
                sha512,
                sha1: file.hashes.sha1,
                download_url: Some(file.url),
                file_size,
            });
            dep_by_filename.insert(file.filename.to_ascii_lowercase(), required_by);
        }
    }

    if !dep_by_filename.is_empty() {
        meta.save(meta_path)?;
    }

    let installed = list_installed_mods(mods_dir, meta_path)?
        .into_iter()
        .filter_map(|m| {
            let key = m.base_filename.to_ascii_lowercase();
            dep_by_filename.get(&key).map(|req_by| InstalledModReport {
                entry: m,
                is_dependency: req_by.is_some(),
                required_by: req_by.clone(),
            })
        })
        .collect();

    Ok(AddModOutcome {
        installed,
        skipped_existing,
        failed_targets,
        failed_dependencies,
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_modrinth_tree<'a>(
    project_ref: &'a str,
    pinned_version_id: Option<&'a str>,
    required_by: Option<String>,
    mc_version: &'a str,
    loader_slug: &'a str,
    install_deps: bool,
    existing_meta: &'a ModsMetadata,
    visited: &'a mut HashSet<String>,
    planned: &'a mut Vec<(ModrinthProject, ModrinthVersion, ModrinthFile, Option<String>)>,
    skipped_existing: &'a mut Vec<String>,
    failed_dependencies: &'a mut Vec<ModDependencyFailure>,
    downloader: &'a Downloader,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(async move {
        let proj_url = format!("{MODRINTH_API_BASE}/project/{project_ref}");
        let project: ModrinthProject = downloader.get_json(&proj_url).await?;
        if !visited.insert(project.id.clone()) {
            return Ok(());
        }
        if existing_meta.has_project_id(&project.id) {
            if required_by.is_none() {
                skipped_existing.push(project.slug.clone());
            }
            return Ok(());
        }

        let chosen_version = if let Some(vid) = pinned_version_id {
            let ver_url = format!("{MODRINTH_API_BASE}/version/{vid}");
            match downloader.get_json::<ModrinthVersion>(&ver_url).await {
                Ok(v) => v,
                Err(_) => {
                    // Fallback to latest compatible version for this MC + loader if pinned version fails
                    let loaders_json = format!("[\"{loader_slug}\"]");
                    let versions_json = format!("[\"{mc_version}\"]");
                    let list_url = format!("{MODRINTH_API_BASE}/project/{}/version", project.id);
                    let candidates: Vec<ModrinthVersion> = downloader
                        .get_json_query(
                            &list_url,
                            &[
                                ("loaders", loaders_json.as_str()),
                                ("game_versions", versions_json.as_str()),
                            ],
                        )
                        .await?;
                    pick_best_version(candidates).ok_or_else(|| {
                        WmlError::Config(format!(
                            "No Modrinth version of '{}' found compatible with Minecraft {} ({}).",
                            project.slug, mc_version, loader_slug
                        ))
                    })?
                }
            }
        } else {
            let loaders_json = format!("[\"{loader_slug}\"]");
            let versions_json = format!("[\"{mc_version}\"]");
            let ver_url = format!("{MODRINTH_API_BASE}/project/{}/version", project.id);
            let candidates: Vec<ModrinthVersion> = downloader
                .get_json_query(
                    &ver_url,
                    &[
                        ("loaders", loaders_json.as_str()),
                        ("game_versions", versions_json.as_str()),
                    ],
                )
                .await?;
            pick_best_version(candidates).ok_or_else(|| {
                WmlError::Config(format!(
                    "No Modrinth version of '{}' found compatible with Minecraft {} ({}).",
                    project.slug, mc_version, loader_slug
                ))
            })?
        };

        let primary_file = chosen_version.primary_file().cloned().ok_or_else(|| {
            WmlError::Config(format!(
                "Modrinth version '{}' of '{}' has no downloadable file",
                chosen_version.version_number, project.slug
            ))
        })?;

        let deps = if install_deps {
            chosen_version
                .dependencies
                .iter()
                .filter(|d| d.dependency_type.eq_ignore_ascii_case("required"))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        let parent_slug = project.slug.clone();
        planned.push((project, chosen_version, primary_file, required_by));

        for dep in deps {
            if let Some(dep_proj) = dep.project_id.as_deref() {
                if let Err(err) = resolve_modrinth_tree(
                    dep_proj,
                    dep.version_id.as_deref(),
                    Some(parent_slug.clone()),
                    mc_version,
                    loader_slug,
                    true,
                    existing_meta,
                    visited,
                    planned,
                    skipped_existing,
                    failed_dependencies,
                    downloader,
                )
                .await
                {
                    failed_dependencies.push(ModDependencyFailure {
                        dependency: dep_proj.to_string(),
                        required_by: parent_slug.clone(),
                        reason: err.to_string(),
                    });
                }
            } else if let Some(dep_ver_id) = dep.version_id.as_deref() {
                let ver_url = format!("{MODRINTH_API_BASE}/version/{dep_ver_id}");
                match downloader.get_json::<ModrinthVersion>(&ver_url).await {
                    Ok(dep_ver) => {
                        if let Err(err) = resolve_modrinth_tree(
                            &dep_ver.project_id,
                            Some(dep_ver_id),
                            Some(parent_slug.clone()),
                            mc_version,
                            loader_slug,
                            true,
                            existing_meta,
                            visited,
                            planned,
                            skipped_existing,
                            failed_dependencies,
                            downloader,
                        )
                        .await
                        {
                            failed_dependencies.push(ModDependencyFailure {
                                dependency: dep_ver.project_id,
                                required_by: parent_slug.clone(),
                                reason: err.to_string(),
                            });
                        }
                    }
                    Err(err) => {
                        failed_dependencies.push(ModDependencyFailure {
                            dependency: dep_ver_id.to_string(),
                            required_by: parent_slug.clone(),
                            reason: err.to_string(),
                        });
                    }
                }
            }
        }

        Ok(())
    })
}

fn pick_best_version(mut versions: Vec<ModrinthVersion>) -> Option<ModrinthVersion> {
    if versions.is_empty() {
        return None;
    }
    if let Some(pos) = versions
        .iter()
        .position(|v| v.version_type.eq_ignore_ascii_case("release"))
    {
        return Some(versions.remove(pos));
    }
    if let Some(pos) = versions
        .iter()
        .position(|v| v.version_type.eq_ignore_ascii_case("beta"))
    {
        return Some(versions.remove(pos));
    }
    versions.into_iter().next()
}

/// Checks or updates one or all Modrinth-recognized mods in `mods/` to the latest compatible version.
#[allow(clippy::too_many_arguments)]
pub async fn update_mods(
    filter_name: Option<&str>,
    instance: &Instance,
    mods_dir: &Path,
    meta_path: &Path,
    check_only: bool,
    downloader: &Downloader,
    sink: &dyn EventSink,
) -> Result<Vec<ModUpdateStatus>> {
    let loader_slug = modrinth_loader_slug(instance.loader).ok_or_else(|| {
        WmlError::Config(format!(
            "Instance '{}' is vanilla and has no loader mods to update.",
            instance.name
        ))
    })?;

    // First identify any manually placed .jar files via SHA-512 hash lookup
    let all_mods = identify_untracked_mods(mods_dir, meta_path, downloader).await?;
    let targets: Vec<InstalledMod> = match filter_name {
        Some(q) => vec![find_matching_mod(&all_mods, q)?.clone()],
        None => all_mods
            .into_iter()
            .filter(|m| m.source == ModSource::Modrinth)
            .collect(),
    };

    if targets.is_empty() {
        return Ok(Vec::new());
    }

    let hashes: Vec<String> = targets.iter().map(|m| m.sha512.clone()).collect();
    let update_url = format!("{MODRINTH_API_BASE}/version_files/update");
    let payload = json!({
        "hashes": hashes,
        "algorithm": "sha512",
        "loaders": [loader_slug],
        "game_versions": [&instance.minecraft_version],
    });
    let latest_map: HashMap<String, ModrinthVersion> =
        downloader.post_json(&update_url, &payload).await?;

    let mut statuses = Vec::new();
    let mut to_download: Vec<(InstalledMod, ModrinthVersion, ModrinthFile)> = Vec::new();

    for m in &targets {
        let Some(latest) = latest_map
            .get(&m.sha512)
            .or_else(|| latest_map.get(&m.sha512.to_ascii_lowercase()))
        else {
            continue;
        };
        let Some(file) = latest.primary_file() else {
            continue;
        };
        let new_hash = file.hashes.sha512.as_deref().unwrap_or("");
        let has_update = m.version_id.as_deref() != Some(latest.id.as_str())
            && !new_hash.eq_ignore_ascii_case(&m.sha512);

        statuses.push(ModUpdateStatus {
            name: m.name.clone(),
            slug: m.slug.clone(),
            current_version: m
                .version_number
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            latest_version: latest.version_number.clone(),
            old_filename: m.filename.clone(),
            new_filename: if m.enabled {
                file.filename.clone()
            } else {
                format!("{}.disabled", file.filename)
            },
            update_available: has_update,
            updated: false,
        });

        if has_update && !check_only {
            to_download.push((m.clone(), latest.clone(), file.clone()));
        }
    }

    if check_only || to_download.is_empty() {
        return Ok(statuses);
    }

    let mut tasks = Vec::with_capacity(to_download.len());
    for (old_mod, _, file) in &to_download {
        let dest_name = if old_mod.enabled {
            file.filename.clone()
        } else {
            format!("{}.disabled", file.filename)
        };
        let checksum = file
            .hashes
            .sha512
            .clone()
            .map(Checksum::Sha512)
            .or_else(|| file.hashes.sha1.clone().map(Checksum::Sha1));
        tasks.push(DownloadTask {
            urls: vec![file.url.clone()],
            dest: mods_dir.join(dest_name),
            checksum,
            label: file.filename.clone(),
            expected_size: file.size,
        });
    }

    let _stats = downloader.download_many("update_mods", tasks, sink).await?;

    let mut meta = ModsMetadata::load(meta_path)?;
    for (old_mod, latest, file) in to_download {
        let dest_name = if old_mod.enabled {
            file.filename.clone()
        } else {
            format!("{}.disabled", file.filename)
        };
        let new_path = mods_dir.join(&dest_name);
        if old_mod.path != new_path && old_mod.path.is_file() {
            let _ = fs::remove_file(&old_mod.path);
        }
        meta.remove_by_filename(&old_mod.base_filename);
        let new_sha512 = match file.hashes.sha512 {
            Some(h) if !h.is_empty() => h,
            _ => compute_file_sha512(&new_path)?,
        };
        let file_size = file.size.or_else(|| fs::metadata(&new_path).ok().map(|md| md.len()));
        meta.upsert(ModMetaEntry {
            filename: file.filename.clone(),
            source: ModSource::Modrinth,
            project_id: Some(latest.project_id),
            slug: old_mod.slug.clone(),
            name: Some(old_mod.name.clone()),
            version_id: Some(latest.id),
            version_number: Some(latest.version_number),
            sha512: new_sha512,
            sha1: file.hashes.sha1,
            download_url: Some(file.url),
            file_size,
        });

        if let Some(st) = statuses
            .iter_mut()
            .find(|s| s.old_filename == old_mod.filename)
        {
            st.updated = true;
        }
    }
    meta.save(meta_path)?;

    Ok(statuses)
}

/// Enables or disables an installed mod by toggling `.jar` <-> `.jar.disabled`.
pub fn set_mod_enabled(
    query: &str,
    enabled: bool,
    mods_dir: &Path,
    meta_path: &Path,
) -> Result<InstalledMod> {
    let all = list_installed_mods(mods_dir, meta_path)?;
    let target = find_matching_mod(&all, query)?;
    if target.enabled == enabled {
        return Ok(target.clone());
    }

    let new_filename = if enabled {
        target.base_filename.clone()
    } else {
        format!("{}.disabled", target.base_filename)
    };
    let new_path = mods_dir.join(&new_filename);
    fs::rename(&target.path, &new_path).map_err(|e| WmlError::io_path(&new_path, e))?;

    let mut updated = target.clone();
    updated.enabled = enabled;
    updated.filename = new_filename;
    updated.path = new_path;
    Ok(updated)
}

/// Removes an installed mod file from `mods/` and cleans its metadata record from `mods-meta.json`.
pub fn remove_mod(query: &str, mods_dir: &Path, meta_path: &Path) -> Result<InstalledMod> {
    let all = list_installed_mods(mods_dir, meta_path)?;
    let target = find_matching_mod(&all, query)?.clone();
    if target.path.is_file() {
        fs::remove_file(&target.path).map_err(|e| WmlError::io_path(&target.path, e))?;
    }
    let mut meta = ModsMetadata::load(meta_path)?;
    meta.remove_by_filename(&target.base_filename);
    meta.save(meta_path)?;
    Ok(target)
}

fn find_matching_mod<'a>(mods: &'a [InstalledMod], query: &str) -> Result<&'a InstalledMod> {
    let q = query.trim();
    if q.is_empty() {
        return Err(WmlError::Config("Mod name cannot be empty".into()));
    }
    // 1. Exact match on slug, project_id, filename, base_filename, or display name
    if let Some(m) = mods.iter().find(|m| {
        m.slug
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case(q))
            .unwrap_or(false)
            || m.project_id
                .as_deref()
                .map(|s| s.eq_ignore_ascii_case(q))
                .unwrap_or(false)
            || m.filename.eq_ignore_ascii_case(q)
            || m.base_filename.eq_ignore_ascii_case(q)
            || m.name.eq_ignore_ascii_case(q)
    }) {
        return Ok(m);
    }

    // 2. Unique prefix / substring match
    let ql = q.to_ascii_lowercase();
    let matches: Vec<&InstalledMod> = mods
        .iter()
        .filter(|m| {
            m.name.to_ascii_lowercase().contains(&ql)
                || m.base_filename.to_ascii_lowercase().contains(&ql)
                || m.slug
                    .as_deref()
                    .map(|s| s.to_ascii_lowercase().contains(&ql))
                    .unwrap_or(false)
        })
        .collect();
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(WmlError::Config(format!(
            "No matching mod found in this instance: '{q}'"
        ))),
        _ => {
            let names: Vec<&str> = matches.iter().map(|m| m.filename.as_str()).collect();
            Err(WmlError::Config(format!(
                "Ambiguous mod query '{q}' matched multiple files: {}",
                names.join(", ")
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_roundtrip_and_enable_disable_remove_work() {
        let tmp = tempfile::tempdir().unwrap();
        let mods_dir = tmp.path().join("mods");
        let meta_path = tmp.path().join("mods-meta.json");
        fs::create_dir_all(&mods_dir).unwrap();

        let jar_path = mods_dir.join("sodium-fabric-0.6.0.jar");
        fs::write(&jar_path, b"fake-sodium-jar-bytes").unwrap();
        let hash = compute_file_sha512(&jar_path).unwrap();

        let mut meta = ModsMetadata::default();
        meta.upsert(ModMetaEntry {
            filename: "sodium-fabric-0.6.0.jar".into(),
            source: ModSource::Modrinth,
            project_id: Some("AANobbMI".into()),
            slug: Some("sodium".into()),
            name: Some("Sodium".into()),
            version_id: Some("ver123".into()),
            version_number: Some("0.6.0".into()),
            sha512: hash.clone(),
            sha1: None,
            download_url: Some("https://cdn.modrinth.com/data/AANobbMI/versions/ver123/sodium-fabric-0.6.0.jar".into()),
            file_size: Some(21),
        });
        meta.save(&meta_path).unwrap();

        let listed = list_installed_mods(&mods_dir, &meta_path).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].slug.as_deref(), Some("sodium"));
        assert!(listed[0].enabled);
        assert_eq!(listed[0].source, ModSource::Modrinth);

        // Disable via `.jar` -> `.jar.disabled`
        let disabled = set_mod_enabled("sodium", false, &mods_dir, &meta_path).unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.filename, "sodium-fabric-0.6.0.jar.disabled");
        assert!(mods_dir.join("sodium-fabric-0.6.0.jar.disabled").is_file());
        assert!(!jar_path.exists());

        // List still shows disabled mod with preserved metadata
        let listed2 = list_installed_mods(&mods_dir, &meta_path).unwrap();
        assert_eq!(listed2.len(), 1);
        assert!(!listed2[0].enabled);
        assert_eq!(listed2[0].slug.as_deref(), Some("sodium"));

        // Re-enable via `.jar.disabled` -> `.jar`
        let enabled = set_mod_enabled("sodium", true, &mods_dir, &meta_path).unwrap();
        assert!(enabled.enabled);
        assert!(jar_path.is_file());

        // Remove deletes file and cleans metadata
        let removed = remove_mod("sodium", &mods_dir, &meta_path).unwrap();
        assert_eq!(removed.base_filename, "sodium-fabric-0.6.0.jar");
        assert!(!jar_path.exists());
        let reloaded_meta = ModsMetadata::load(&meta_path).unwrap();
        assert!(reloaded_meta.mods.is_empty());
    }

    #[test]
    fn deserializes_modrinth_search_and_hash_lookup_payloads() {
        let search_json = r#"{
            "offset": 10,
            "limit": 10,
            "total_hits": 42,
            "hits": [{
                "project_id": "AANobbMI",
                "slug": "sodium",
                "title": "Sodium",
                "description": "Modern rendering engine",
                "downloads": 50000000,
                "categories": ["fabric", "optimization"]
            }]
        }"#;
        let parsed: ModrinthSearchResponse = serde_json::from_str(search_json).unwrap();
        assert_eq!(parsed.hits.len(), 1);
        assert_eq!(parsed.hits[0].slug, "sodium");
        assert_eq!(parsed.total_hits, 42);
        assert_eq!(parsed.offset, 10);

        let hash_json = r#"{
            "abcdef1234": {
                "id": "ver999",
                "project_id": "AANobbMI",
                "version_number": "0.6.5+mc1.21.4",
                "version_type": "release",
                "files": [{
                    "url": "https://cdn.modrinth.com/data/AANobbMI/versions/ver999/sodium-fabric-0.6.5.jar",
                    "filename": "sodium-fabric-0.6.5.jar",
                    "primary": true,
                    "hashes": { "sha512": "abcdef1234" }
                }],
                "dependencies": [{
                    "project_id": "P7dR8mSH",
                    "dependency_type": "required"
                }]
            }
        }"#;
        let map: HashMap<String, ModrinthVersion> = serde_json::from_str(hash_json).unwrap();
        let ver = map.get("abcdef1234").unwrap();
        assert_eq!(ver.project_id, "AANobbMI");
        assert_eq!(ver.primary_file().unwrap().filename, "sodium-fabric-0.6.5.jar");
        assert_eq!(ver.dependencies.len(), 1);
    }
}
