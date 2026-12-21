pub mod nbt;

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::config::atomic_write_bytes;
use crate::download::{Checksum, DownloadTask, Downloader};
use crate::error::{Result, WmlError};
use crate::events::EventSink;
use crate::mods::{
    compute_file_sha512, list_installed_mods, ModMetaEntry, ModSearchPage, ModSearchResult,
    ModSource, ModsMetadata, ModrinthVersion, MODRINTH_API_BASE,
};
use nbt::{parse_gzipped_nbt, parse_nbt, write_nbt, NbtTag};

/// Kind of non-mod pack stored inside an instance directory (`resourcepacks` / `shaderpacks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentPackKind {
    ResourcePack,
    ShaderPack,
}

impl ContentPackKind {
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepacks",
            Self::ShaderPack => "shaderpacks",
        }
    }

    pub fn meta_filename(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepacks-meta.json",
            Self::ShaderPack => "shaderpacks-meta.json",
        }
    }

    pub fn modrinth_project_type(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shader",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shaderpack",
        }
    }
}

impl fmt::Display for ContentPackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ResourcePack => write!(f, "resourcepack"),
            Self::ShaderPack => write!(f, "shaderpack"),
        }
    }
}

/// Live view of a resource pack or shader pack in `resourcepacks/` or `shaderpacks/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentPackEntry {
    pub kind: ContentPackKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_number: Option<String>,
    pub enabled: bool,
    pub source: ModSource,
    pub filename: String,
    pub base_filename: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentPackFailure {
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddContentPacksOutcome {
    pub installed: Vec<ContentPackEntry>,
    pub skipped_existing: Vec<String>,
    pub failed: Vec<ContentPackFailure>,
}

#[derive(Debug, Deserialize)]
struct ModrinthProjectLite {
    id: String,
    slug: String,
    title: String,
}

#[derive(Debug, Deserialize)]
struct ModrinthSearchResponseLite {
    #[serde(default)]
    hits: Vec<ModrinthSearchHitLite>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    total_hits: usize,
}

#[derive(Debug, Deserialize)]
struct ModrinthSearchHitLite {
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

/// Lists all resource packs or shader packs in `<game_dir>/{resourcepacks,shaderpacks}/`.
pub fn list_content_packs(
    kind: ContentPackKind,
    game_dir: &Path,
    instance_dir: &Path,
) -> Result<Vec<ContentPackEntry>> {
    let dir = game_dir.join(kind.dir_name());
    let meta_path = instance_dir.join(kind.meta_filename());
    let meta = ModsMetadata::load(&meta_path)?;
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| WmlError::io_path(&dir, e))? {
        let entry = entry.map_err(|e| WmlError::io_path(&dir, e))?;
        let path = entry.path();
        let Some(fname) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        let lower = fname.to_ascii_lowercase();
        let is_dir = path.is_dir();
        let (enabled, base_filename) = if is_dir {
            if lower.ends_with(".disabled") {
                (false, fname[..fname.len() - ".disabled".len()].to_string())
            } else {
                (true, fname.clone())
            }
        } else if lower.ends_with(".zip") {
            (true, fname.clone())
        } else if lower.ends_with(".zip.disabled") {
            (false, fname[..fname.len() - ".disabled".len()].to_string())
        } else {
            continue;
        };

        let size_bytes = if is_dir {
            dir_size_bytes(&path)
        } else {
            fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
        };
        let meta_rec = meta.find_by_filename(&base_filename);
        let display_name = meta_rec
            .and_then(|r| r.name.clone().or_else(|| r.slug.clone()))
            .unwrap_or_else(|| base_filename.trim_end_matches(".zip").to_string());

        out.push(ContentPackEntry {
            kind,
            name: display_name,
            slug: meta_rec.and_then(|r| r.slug.clone()),
            project_id: meta_rec.and_then(|r| r.project_id.clone()),
            version_number: meta_rec.and_then(|r| r.version_number.clone()),
            enabled,
            source: meta_rec.map(|r| r.source).unwrap_or(ModSource::Local),
            filename: fname,
            base_filename,
            is_dir,
            size_bytes,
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

/// Searches Modrinth API v2 for resource packs or shader packs compatible with `mc_version`.
pub async fn search_content_packs_page(
    kind: ContentPackKind,
    query: &str,
    mc_version: &str,
    offset: usize,
    limit: usize,
    downloader: &Downloader,
) -> Result<ModSearchPage> {
    let facets = vec![
        vec![format!("project_type:{}", kind.modrinth_project_type())],
        vec![format!("versions:{mc_version}")],
    ];
    let facets_json =
        serde_json::to_string(&facets).map_err(|e| WmlError::json("serializing pack facets", e))?;
    let eff_limit = limit.clamp(1, 100);
    let limit_str = eff_limit.to_string();
    let offset_str = offset.to_string();
    let url = format!("{MODRINTH_API_BASE}/search");
    let index = if query.trim().is_empty() {
        "downloads"
    } else {
        "relevance"
    };
    let resp: ModrinthSearchResponseLite = downloader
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

/// Adds one or more resource packs / shader packs from local `.zip` paths or Modrinth slugs/IDs.
#[allow(clippy::too_many_arguments)]
pub async fn add_content_packs(
    kind: ContentPackKind,
    targets: &[String],
    mc_version: &str,
    game_dir: &Path,
    instance_dir: &Path,
    downloader: &Downloader,
    sink: &dyn EventSink,
) -> Result<AddContentPacksOutcome> {
    let dest_dir = game_dir.join(kind.dir_name());
    fs::create_dir_all(&dest_dir).map_err(|e| WmlError::io_path(&dest_dir, e))?;
    let meta_path = instance_dir.join(kind.meta_filename());
    let mut meta = ModsMetadata::load(&meta_path)?;

    let mut installed_bases: HashSet<String> = HashSet::new();
    let mut skipped_existing = Vec::new();
    let mut failed = Vec::new();
    let mut remote_planned: Vec<(
        ModrinthProjectLite,
        ModrinthVersion,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<u64>,
    )> = Vec::new();

    for raw_target in targets {
        let target = raw_target.trim();
        if target.is_empty() {
            continue;
        }
        let path = Path::new(target);
        let looks_local = path.exists()
            || target.to_ascii_lowercase().ends_with(".zip")
            || target.contains('/')
            || target.contains('\\');

        if looks_local {
            if !path.exists() {
                failed.push(ContentPackFailure {
                    target: target.to_string(),
                    reason: format!("Local file or directory not found: '{target}'"),
                });
                continue;
            }
            let Some(fname) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                failed.push(ContentPackFailure {
                    target: target.to_string(),
                    reason: "Invalid filename".into(),
                });
                continue;
            };
            let dest = dest_dir.join(&fname);
            if path.is_dir() {
                if path.canonicalize().ok() != dest.canonicalize().ok() {
                    if let Err(e) = crate::modpack::archive::copy_dir_recursive(path, &dest) {
                        failed.push(ContentPackFailure {
                            target: target.to_string(),
                            reason: e.to_string(),
                        });
                        continue;
                    }
                }
                meta.upsert(ModMetaEntry {
                    filename: fname.clone(),
                    source: ModSource::Local,
                    project_id: None,
                    slug: None,
                    name: None,
                    version_id: None,
                    version_number: None,
                    sha512: String::new(),
                    sha1: None,
                    download_url: None,
                    file_size: Some(dir_size_bytes(&dest)),
                });
                installed_bases.insert(fname.to_ascii_lowercase());
                continue;
            }
            if path.canonicalize().ok() != dest.canonicalize().ok() {
                if let Err(e) = fs::copy(path, &dest) {
                    failed.push(ContentPackFailure {
                        target: target.to_string(),
                        reason: e.to_string(),
                    });
                    continue;
                }
            }
            let sha512 = compute_file_sha512(&dest)?;
            meta.upsert(ModMetaEntry {
                filename: fname.clone(),
                source: ModSource::Local,
                project_id: None,
                slug: None,
                name: None,
                version_id: None,
                version_number: None,
                sha512,
                sha1: None,
                download_url: None,
                file_size: fs::metadata(&dest).ok().map(|md| md.len()),
            });
            installed_bases.insert(fname.to_ascii_lowercase());
            continue;
        }

        // Modrinth slug / project_id resolution
        let proj_url = format!("{MODRINTH_API_BASE}/project/{target}");
        let proj: ModrinthProjectLite = match downloader.get_json(&proj_url).await {
            Ok(p) => p,
            Err(e) => {
                failed.push(ContentPackFailure {
                    target: target.to_string(),
                    reason: e.to_string(),
                });
                continue;
            }
        };
        if meta.has_project_id(&proj.id) {
            skipped_existing.push(proj.slug);
            continue;
        }

        let versions_json = format!("[\"{mc_version}\"]");
        let ver_url = format!("{MODRINTH_API_BASE}/project/{}/version", proj.id);
        let candidates: Vec<ModrinthVersion> = match downloader
            .get_json_query(&ver_url, &[("game_versions", versions_json.as_str())])
            .await
        {
            Ok(v) => v,
            Err(e) => {
                failed.push(ContentPackFailure {
                    target: target.to_string(),
                    reason: e.to_string(),
                });
                continue;
            }
        };
        let chosen = candidates
            .iter()
            .find(|v| v.version_type.eq_ignore_ascii_case("release"))
            .or_else(|| candidates.first())
            .cloned();
        let Some(ver) = chosen else {
            failed.push(ContentPackFailure {
                target: target.to_string(),
                reason: format!(
                    "No compatible {} version of '{}' for Minecraft {}",
                    kind.label(),
                    proj.slug,
                    mc_version
                ),
            });
            continue;
        };
        let Some(file) = ver.files.iter().find(|f| f.primary).or_else(|| ver.files.first()) else {
            failed.push(ContentPackFailure {
                target: target.to_string(),
                reason: "Modrinth version has no downloadable file".into(),
            });
            continue;
        };
        remote_planned.push((
            proj,
            ver.clone(),
            file.filename.clone(),
            file.url.clone(),
            file.hashes.sha512.clone(),
            file.hashes.sha1.clone(),
            file.size,
        ));
    }

    if !remote_planned.is_empty() {
        let tasks: Vec<DownloadTask> = remote_planned
            .iter()
            .map(|(_, _, fname, url, sha512, _, size_opt)| DownloadTask {
                urls: vec![url.clone()],
                dest: dest_dir.join(fname),
                checksum: sha512.clone().map(Checksum::Sha512),
                label: fname.clone(),
                expected_size: *size_opt,
            })
            .collect();
        let batch_code = match kind {
            ContentPackKind::ResourcePack => "download_resourcepacks",
            ContentPackKind::ShaderPack => "download_shaders",
        };
        let _stats = downloader.download_many(batch_code, tasks, sink).await?;

        for (proj, ver, fname, url, sha512_opt, sha1_opt, size_opt) in remote_planned {
            let dest = dest_dir.join(&fname);
            let sha512 = match sha512_opt {
                Some(h) if !h.is_empty() => h,
                _ => compute_file_sha512(&dest)?,
            };
            meta.upsert(ModMetaEntry {
                filename: fname.clone(),
                source: ModSource::Modrinth,
                project_id: Some(proj.id),
                slug: Some(proj.slug),
                name: Some(proj.title),
                version_id: Some(ver.id),
                version_number: Some(ver.version_number),
                sha512,
                sha1: sha1_opt,
                download_url: Some(url),
                file_size: size_opt.or_else(|| fs::metadata(&dest).ok().map(|md| md.len())),
            });
            installed_bases.insert(fname.to_ascii_lowercase());
        }
    }

    meta.save(&meta_path)?;
    let installed = list_content_packs(kind, game_dir, instance_dir)?
        .into_iter()
        .filter(|e| installed_bases.contains(&e.base_filename.to_ascii_lowercase()))
        .collect();

    Ok(AddContentPacksOutcome {
        installed,
        skipped_existing,
        failed,
    })
}

/// Enables or disables a resource pack or shader pack by toggling `.disabled`.
pub fn set_content_pack_enabled(
    kind: ContentPackKind,
    query: &str,
    enabled: bool,
    game_dir: &Path,
    instance_dir: &Path,
) -> Result<ContentPackEntry> {
    let all = list_content_packs(kind, game_dir, instance_dir)?;
    let target = find_matching_pack(&all, query, kind)?.clone();
    if target.enabled == enabled {
        return Ok(target);
    }
    let dir = game_dir.join(kind.dir_name());
    let new_filename = if enabled {
        target.base_filename.clone()
    } else {
        format!("{}.disabled", target.base_filename)
    };
    let new_path = dir.join(&new_filename);
    fs::rename(&target.path, &new_path).map_err(|e| WmlError::io_path(&new_path, e))?;
    let mut updated = target;
    updated.enabled = enabled;
    updated.filename = new_filename;
    updated.path = new_path;
    Ok(updated)
}

/// Removes a resource pack or shader pack and cleans its metadata.
pub fn remove_content_pack(
    kind: ContentPackKind,
    query: &str,
    game_dir: &Path,
    instance_dir: &Path,
) -> Result<ContentPackEntry> {
    let all = list_content_packs(kind, game_dir, instance_dir)?;
    let target = find_matching_pack(&all, query, kind)?.clone();
    if target.is_dir {
        fs::remove_dir_all(&target.path).map_err(|e| WmlError::io_path(&target.path, e))?;
    } else if target.path.is_file() {
        fs::remove_file(&target.path).map_err(|e| WmlError::io_path(&target.path, e))?;
    }
    let meta_path = instance_dir.join(kind.meta_filename());
    let mut meta = ModsMetadata::load(&meta_path)?;
    meta.remove_by_filename(&target.base_filename);
    meta.save(&meta_path)?;
    Ok(target)
}

fn find_matching_pack<'a>(
    items: &'a [ContentPackEntry],
    query: &str,
    kind: ContentPackKind,
) -> Result<&'a ContentPackEntry> {
    let q = query.trim();
    if let Some(found) = items.iter().find(|i| {
        i.slug
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case(q))
            .unwrap_or(false)
            || i.filename.eq_ignore_ascii_case(q)
            || i.base_filename.eq_ignore_ascii_case(q)
            || i.name.eq_ignore_ascii_case(q)
    }) {
        return Ok(found);
    }
    let ql = q.to_ascii_lowercase();
    let matches: Vec<&ContentPackEntry> = items
        .iter()
        .filter(|i| {
            i.name.to_ascii_lowercase().contains(&ql)
                || i.base_filename.to_ascii_lowercase().contains(&ql)
                || i.slug
                    .as_deref()
                    .map(|s| s.to_ascii_lowercase().contains(&ql))
                    .unwrap_or(false)
        })
        .collect();
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(WmlError::Config(format!(
            "No matching {} found: '{q}'",
            kind.label()
        ))),
        _ => Err(WmlError::Config(format!(
            "Ambiguous {} query '{q}': {}",
            kind.label(),
            matches
                .iter()
                .map(|m| m.filename.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

// ── Worlds (`saves/`) ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldInfo {
    pub folder: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_mode: Option<String>,
    pub hardcore: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played_ms: Option<i64>,
    pub has_level_dat: bool,
    pub file_count: usize,
    pub size_bytes: u64,
    pub path: PathBuf,
}

pub fn list_worlds(game_dir: &Path) -> Result<Vec<WorldInfo>> {
    let saves_dir = game_dir.join("saves");
    if !saves_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut worlds = Vec::new();
    for entry in fs::read_dir(&saves_dir).map_err(|e| WmlError::io_path(&saves_dir, e))? {
        let entry = entry.map_err(|e| WmlError::io_path(&saves_dir, e))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(folder) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let mut name = folder.clone();
        let mut game_mode = None;
        let mut hardcore = false;
        let mut mc_version = None;
        let mut last_played_ms = None;

        let level_dat = path.join("level.dat");
        let has_level_dat = level_dat.is_file();
        if has_level_dat {
            if let Ok(bytes) = fs::read(&level_dat) {
                if let Ok((_, root)) = parse_gzipped_nbt(&bytes) {
                    if let Some(data) = root.get("Data") {
                        if let Some(ln) = data.get("LevelName").and_then(NbtTag::as_str) {
                            if !ln.trim().is_empty() {
                                name = ln.to_string();
                            }
                        }
                        if let Some(gt) = data.get("GameType").and_then(NbtTag::as_int) {
                            game_mode = Some(
                                match gt {
                                    0 => "survival",
                                    1 => "creative",
                                    2 => "adventure",
                                    3 => "spectator",
                                    _ => "unknown",
                                }
                                .to_string(),
                            );
                        }
                        hardcore = data
                            .get("hardcore")
                            .and_then(NbtTag::as_byte)
                            .map(|b| b != 0)
                            .unwrap_or(false);
                        mc_version = data
                            .get("Version")
                            .and_then(|v| v.get("Name"))
                            .and_then(NbtTag::as_str)
                            .map(str::to_string);
                        last_played_ms = data
                            .get("LastPlayed")
                            .and_then(NbtTag::as_long)
                            .filter(|&v| v > 0);
                    }
                }
            }
        }

        let (file_count, size_bytes) = dir_file_count_and_size(&path);
        worlds.push(WorldInfo {
            folder,
            name,
            game_mode,
            hardcore,
            mc_version,
            last_played_ms,
            has_level_dat,
            file_count,
            size_bytes,
            path,
        });
    }

    worlds.sort_by(|a, b| {
        b.last_played_ms
            .cmp(&a.last_played_ms)
            .then_with(|| a.folder.cmp(&b.folder))
    });
    Ok(worlds)
}

pub fn find_world(game_dir: &Path, query: &str) -> Result<WorldInfo> {
    let worlds = list_worlds(game_dir)?;
    let q = query.trim();
    if let Some(w) = worlds
        .iter()
        .find(|w| w.folder.eq_ignore_ascii_case(q) || w.name.eq_ignore_ascii_case(q))
    {
        return Ok(w.clone());
    }
    let ql = q.to_ascii_lowercase();
    let matches: Vec<&WorldInfo> = worlds
        .iter()
        .filter(|w| {
            w.folder.to_ascii_lowercase().contains(&ql) || w.name.to_ascii_lowercase().contains(&ql)
        })
        .collect();
    match matches.len() {
        1 => Ok(matches[0].clone()),
        0 => Err(WmlError::Config(format!(
            "World '{q}' not found in this instance"
        ))),
        _ => Err(WmlError::Config(format!(
            "Ambiguous world name '{q}': {}",
            matches
                .iter()
                .map(|w| w.folder.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// Backs up a world directory to a compressed `.zip` archive.
pub fn backup_world(
    game_dir: &Path,
    instance_dir: &Path,
    query: &str,
    output_override: Option<&Path>,
) -> Result<(WorldInfo, PathBuf)> {
    let world = find_world(game_dir, query)?;
    let dest = match output_override {
        Some(p) => p.to_path_buf(),
        None => {
            let backups_dir = instance_dir.join("backups");
            fs::create_dir_all(&backups_dir).map_err(|e| WmlError::io_path(&backups_dir, e))?;
            let ts = Utc::now().format("%Y%m%d-%H%M%S");
            let safe_folder: String = world
                .folder
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                .collect();
            backups_dir.join(format!("world-{safe_folder}-{ts}.zip"))
        }
    };
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
    }

    let tmp_dest = dest.with_extension("zip.tmp");
    let file = File::create(&tmp_dest).map_err(|e| WmlError::io_path(&tmp_dest, e))?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for entry in WalkDir::new(&world.path).into_iter().filter_map(|e| e.ok()) {
        let p = entry.path();
        if p.is_file() {
            let rel = p.strip_prefix(&world.path).unwrap_or(p);
            let archive_path = format!(
                "{}/{}",
                world.folder,
                rel.to_string_lossy().replace('\\', "/")
            );
            writer
                .start_file(&archive_path, options)
                .map_err(|e| WmlError::Archive {
                    context: dest.display().to_string(),
                    message: e.to_string(),
                })?;
            let bytes = fs::read(p).map_err(|e| WmlError::io_path(p, e))?;
            writer.write_all(&bytes).map_err(|e| WmlError::io_path(&tmp_dest, e))?;
        }
    }
    writer.finish().map_err(|e| WmlError::Archive {
        context: dest.display().to_string(),
        message: e.to_string(),
    })?;
    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&tmp_dest, &dest).map_err(|e| WmlError::io_path(&dest, e))?;
    Ok((world, dest))
}

pub fn remove_world(game_dir: &Path, query: &str) -> Result<WorldInfo> {
    let world = find_world(game_dir, query)?;
    fs::remove_dir_all(&world.path).map_err(|e| WmlError::io_path(&world.path, e))?;
    Ok(world)
}

// ── Servers (`servers.dat` NBT) ──────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerEntry {
    pub index: usize,
    pub name: String,
    pub ip: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accept_textures: Option<bool>,
    pub hidden: bool,
}

pub fn list_servers(game_dir: &Path) -> Result<Vec<ServerEntry>> {
    let dat_path = game_dir.join("servers.dat");
    if !dat_path.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&dat_path).map_err(|e| WmlError::io_path(&dat_path, e))?;
    let (_, root) = parse_nbt(&bytes)?;
    let Some(NbtTag::List { items, .. }) = root.get("servers") else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(NbtTag::as_str)
            .unwrap_or("(unnamed)")
            .to_string();
        let ip = item
            .get("ip")
            .and_then(NbtTag::as_str)
            .unwrap_or("")
            .to_string();
        let accept_textures = item.get("acceptTextures").and_then(NbtTag::as_byte).map(|b| b != 0);
        let hidden = item
            .get("hidden")
            .and_then(NbtTag::as_byte)
            .map(|b| b != 0)
            .unwrap_or(false);
        out.push(ServerEntry {
            index: idx + 1,
            name,
            ip,
            accept_textures,
            hidden,
        });
    }
    Ok(out)
}

pub fn add_server(
    game_dir: &Path,
    name: &str,
    ip: &str,
    accept_textures: Option<bool>,
) -> Result<ServerEntry> {
    let name = name.trim();
    let ip = ip.trim();
    if name.is_empty() || ip.is_empty() {
        return Err(WmlError::Config(
            "Server name and address cannot be empty.".into(),
        ));
    }

    fs::create_dir_all(game_dir).map_err(|e| WmlError::io_path(game_dir, e))?;
    let dat_path = game_dir.join("servers.dat");
    let mut entries = load_raw_server_compounds(&dat_path)?;

    let mut new_compound = vec![
        ("name".to_string(), NbtTag::String(name.to_string())),
        ("ip".to_string(), NbtTag::String(ip.to_string())),
    ];
    if let Some(accept) = accept_textures {
        new_compound.push((
            "acceptTextures".to_string(),
            NbtTag::Byte(if accept { 1 } else { 0 }),
        ));
    }
    entries.push(NbtTag::Compound(new_compound));
    save_raw_server_compounds(&dat_path, entries)?;

    let all = list_servers(game_dir)?;
    Ok(all.into_iter().last().expect("just added"))
}

pub fn remove_server(game_dir: &Path, query: &str) -> Result<ServerEntry> {
    let dat_path = game_dir.join("servers.dat");
    let list = list_servers(game_dir)?;
    let q = query.trim();

    let pos = if let Ok(idx) = q.parse::<usize>() {
        if idx >= 1 && idx <= list.len() {
            Some(idx - 1)
        } else {
            None
        }
    } else {
        None
    }
    .or_else(|| {
        list.iter()
            .position(|s| s.name.eq_ignore_ascii_case(q) || s.ip.eq_ignore_ascii_case(q))
    })
    .ok_or_else(|| {
        WmlError::Config(format!("No matching server found in servers.dat: '{q}'"))
    })?;

    let removed = list[pos].clone();
    let mut raw = load_raw_server_compounds(&dat_path)?;
    if pos < raw.len() {
        raw.remove(pos);
    }
    save_raw_server_compounds(&dat_path, raw)?;
    Ok(removed)
}

fn load_raw_server_compounds(dat_path: &Path) -> Result<Vec<NbtTag>> {
    if !dat_path.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(dat_path).map_err(|e| WmlError::io_path(dat_path, e))?;
    let (_, root) = parse_nbt(&bytes)?;
    match root.get("servers") {
        Some(NbtTag::List { items, .. }) => Ok(items.clone()),
        _ => Ok(Vec::new()),
    }
}

fn save_raw_server_compounds(dat_path: &Path, items: Vec<NbtTag>) -> Result<()> {
    let root = NbtTag::Compound(vec![(
        "servers".to_string(),
        NbtTag::List {
            elem_type: 10,
            items,
        },
    )]);
    let encoded = write_nbt("", &root)?;
    atomic_write_bytes(dat_path, &encoded)
}

// ── Summary counts for `wml inst info` ───────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize)]
pub struct InstanceContentCounts {
    pub mods_total: usize,
    pub mods_enabled: usize,
    pub resource_packs: usize,
    pub shader_packs: usize,
    pub worlds: usize,
    pub servers: usize,
}

pub fn summarize_instance_content(game_dir: &Path, instance_dir: &Path) -> InstanceContentCounts {
    let mods = list_installed_mods(&game_dir.join("mods"), &instance_dir.join("mods-meta.json"))
        .unwrap_or_default();
    let mods_enabled = mods.iter().filter(|m| m.enabled).count();
    let rp = list_content_packs(ContentPackKind::ResourcePack, game_dir, instance_dir)
        .map(|v| v.len())
        .unwrap_or(0);
    let sp = list_content_packs(ContentPackKind::ShaderPack, game_dir, instance_dir)
        .map(|v| v.len())
        .unwrap_or(0);
    let worlds = list_worlds(game_dir).map(|v| v.len()).unwrap_or(0);
    let servers = list_servers(game_dir).map(|v| v.len()).unwrap_or(0);
    InstanceContentCounts {
        mods_total: mods.len(),
        mods_enabled,
        resource_packs: rp,
        shader_packs: sp,
        worlds,
        servers,
    }
}

fn dir_file_count_and_size(dir: &Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in WalkDir::new(dir).into_iter().filter_map(|e| e.ok()) {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                count += 1;
                bytes += meta.len();
            }
        }
    }
    (count, bytes)
}

fn dir_size_bytes(dir: &Path) -> u64 {
    dir_file_count_and_size(dir).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NullEventSink;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    #[test]
    fn servers_worlds_and_content_packs_work_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let game_dir = tmp.path().join("game");
        let inst_dir = tmp.path().join("inst");
        fs::create_dir_all(&game_dir).unwrap();
        fs::create_dir_all(&inst_dir).unwrap();

        // 1. Servers (servers.dat NBT)
        let s1 = add_server(&game_dir, "Hypixel", "mc.hypixel.net", Some(true)).unwrap();
        assert_eq!(s1.index, 1);
        let s2 = add_server(&game_dir, "Local", "127.0.0.1:25565", None).unwrap();
        assert_eq!(s2.index, 2);
        assert_eq!(list_servers(&game_dir).unwrap().len(), 2);
        let removed = remove_server(&game_dir, "1").unwrap();
        assert_eq!(removed.name, "Hypixel");
        assert_eq!(list_servers(&game_dir).unwrap().len(), 1);

        // 2. Worlds (`saves/<folder>/level.dat` gzipped NBT + backup + rm)
        let world_dir = game_dir.join("saves").join("survival_1");
        fs::create_dir_all(&world_dir).unwrap();
        let level_nbt = NbtTag::Compound(vec![(
            "Data".into(),
            NbtTag::Compound(vec![
                ("LevelName".into(), NbtTag::String("Survival Base".into())),
                ("GameType".into(), NbtTag::Int(0)),
                ("hardcore".into(), NbtTag::Byte(1)),
                (
                    "Version".into(),
                    NbtTag::Compound(vec![("Name".into(), NbtTag::String("1.21.4".into()))]),
                ),
            ]),
        )]);
        let raw = write_nbt("", &level_nbt).unwrap();
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&raw).unwrap();
        fs::write(world_dir.join("level.dat"), gz.finish().unwrap()).unwrap();

        let worlds = list_worlds(&game_dir).unwrap();
        assert_eq!(worlds.len(), 1);
        assert_eq!(worlds[0].name, "Survival Base");
        assert!(worlds[0].hardcore);
        assert_eq!(worlds[0].mc_version.as_deref(), Some("1.21.4"));

        let (_, backup_zip) = backup_world(&game_dir, &inst_dir, "survival_1", None).unwrap();
        assert!(backup_zip.is_file());
        remove_world(&game_dir, "survival_1").unwrap();
        assert!(list_worlds(&game_dir).unwrap().is_empty());

        // 3. Resource packs & Shader packs (local zip add, disable, enable, rm)
        let rp_zip = tmp.path().join("faithful.zip");
        fs::write(&rp_zip, b"fake-rp-zip").unwrap();
        let sp_zip = tmp.path().join("bsl-shaders.zip");
        fs::write(&sp_zip, b"fake-sp-zip").unwrap();

        let dl = Downloader::new(4).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let rp_res = rt
            .block_on(add_content_packs(
                ContentPackKind::ResourcePack,
                &[rp_zip.display().to_string()],
                "1.21.4",
                &game_dir,
                &inst_dir,
                &dl,
                &NullEventSink,
            ))
            .unwrap();
        assert_eq!(rp_res.installed.len(), 1);
        let dis = set_content_pack_enabled(
            ContentPackKind::ResourcePack,
            "faithful",
            false,
            &game_dir,
            &inst_dir,
        )
        .unwrap();
        assert!(!dis.enabled);
        let en = set_content_pack_enabled(
            ContentPackKind::ResourcePack,
            "faithful",
            true,
            &game_dir,
            &inst_dir,
        )
        .unwrap();
        assert!(en.enabled);

        let sp_res = rt
            .block_on(add_content_packs(
                ContentPackKind::ShaderPack,
                &[sp_zip.display().to_string()],
                "1.21.4",
                &game_dir,
                &inst_dir,
                &dl,
                &NullEventSink,
            ))
            .unwrap();
        assert_eq!(sp_res.installed.len(), 1);

        let counts = summarize_instance_content(&game_dir, &inst_dir);
        assert_eq!(counts.resource_packs, 1);
        assert_eq!(counts.shader_packs, 1);
        assert_eq!(counts.servers, 1);

        remove_content_pack(ContentPackKind::ResourcePack, "faithful", &game_dir, &inst_dir)
            .unwrap();
        remove_content_pack(ContentPackKind::ShaderPack, "bsl", &game_dir, &inst_dir).unwrap();
    }
}
