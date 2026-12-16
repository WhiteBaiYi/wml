use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::debug;

use crate::config::atomic_write_str;
use crate::download::{sha1_hex_sync, Checksum, DownloadTask, Downloader};
use crate::error::{Result, WmlError};
use crate::modpack::archive::safe_extract_path;
use crate::mods::{ModrinthVersion, MODRINTH_API_BASE};

/// Official CurseForge Core API v1 endpoint.
pub const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com/v1";

/// Filename stored inside `<instance_dir>/` tracking restricted mods still awaiting manual download.
pub const PENDING_MODS_FILE: &str = "pending-mods.json";
pub const PENDING_MODS_SCHEMA_VERSION: u32 = 1;

const BATCH_CHUNK_SIZE: usize = 100;

/// CurseForge Minecraft `classId` values used to route downloaded files into the right folder.
const CF_CLASS_MODS: u32 = 6;
const CF_CLASS_RESOURCE_PACKS: u32 = 12;
const CF_CLASS_SHADER_PACKS: u32 = 6552;
const CF_CLASS_DATA_PACKS: u32 = 6945;

fn default_pending_schema_version() -> u32 {
    PENDING_MODS_SCHEMA_VERSION
}

/// Resolves the active CurseForge Core API v1 key using strict priority:
/// `WML_CURSEFORGE_API_KEY env > config.toml curseforge_api_key > compile-time WML_CURSEFORGE_API_KEY`.
pub fn resolve_curseforge_api_key(
    config_override: Option<&str>,
    env_override: Option<&str>,
) -> Option<String> {
    resolve_curseforge_api_key_with_embedded(
        config_override,
        env_override,
        option_env!("WML_CURSEFORGE_API_KEY"),
    )
}

fn resolve_curseforge_api_key_with_embedded(
    config_override: Option<&str>,
    env_override: Option<&str>,
    embedded: Option<&str>,
) -> Option<String> {
    for candidate in [env_override, config_override, embedded] {
        if let Some(raw) = candidate {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Returns the current OS user's default Downloads folder (if available).
pub fn default_downloads_dir() -> Option<PathBuf> {
    directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(Path::to_path_buf))
        .filter(|p| p.is_dir())
}

/// A single entry from a CurseForge modpack's `manifest.json` `files[]` list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurseForgeFileRef {
    pub project_id: u64,
    pub file_id: u64,
}

/// Represents a CurseForge modpack entry that could not be auto-downloaded (most commonly because
/// the mod author disabled 3rd-party distribution, making `downloadUrl` null in the official API).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualCurseForgeMod {
    pub project_id: u64,
    pub file_id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    pub target_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_length: Option<u64>,
    pub download_page_url: String,
}

/// Persisted checklist of restricted CurseForge mods awaiting manual browser download.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingModsFile {
    #[serde(default = "default_pending_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modpack_name: Option<String>,
    #[serde(default)]
    pub items: Vec<ManualCurseForgeMod>,
}

impl Default for PendingModsFile {
    fn default() -> Self {
        Self {
            schema_version: PENDING_MODS_SCHEMA_VERSION,
            modpack_name: None,
            items: Vec::new(),
        }
    }
}

impl PendingModsFile {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut parsed: Self = serde_json::from_str(&raw)
            .map_err(|e| WmlError::json(format!("reading pending mods '{}'", path.display()), e))?;
        if parsed.schema_version == 0 {
            parsed.schema_version = PENDING_MODS_SCHEMA_VERSION;
        }
        Ok(parsed)
    }

    /// Atomically writes `pending-mods.json` when items remain, or removes it cleanly when empty.
    pub fn save_or_remove(&self, path: &Path) -> Result<()> {
        if self.items.is_empty() {
            if path.is_file() {
                let _ = fs::remove_file(path);
            }
            return Ok(());
        }
        let mut copy = self.clone();
        copy.schema_version = PENDING_MODS_SCHEMA_VERSION;
        let raw = serde_json::to_string_pretty(&copy)
            .map_err(|e| WmlError::json("serializing pending mods", e))?;
        atomic_write_str(path, &raw)
    }
}

/// Live status of a single pending mod entry after scanning instance and download folders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingModStatus {
    pub item: ManualCurseForgeMod,
    pub installed: bool,
    pub newly_imported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<PathBuf>,
}

/// Result of reconciling a pending-mods checklist against `<game_dir>` and scanned download directories.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingModsReport {
    pub total: usize,
    pub satisfied: usize,
    pub remaining: usize,
    pub newly_imported: usize,
    pub scanned_dirs: Vec<PathBuf>,
    pub statuses: Vec<PendingModStatus>,
}

/// Resolution result for a CurseForge modpack's file list.
#[derive(Debug, Default)]
pub struct ResolvedCurseForgeFiles {
    pub tasks: Vec<DownloadTask>,
    pub resolved_via_modrinth: usize,
    pub manual_downloads: Vec<ManualCurseForgeMod>,
}

#[derive(Debug, Deserialize)]
struct CfListResponse<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct CfSingleResponse<T> {
    data: T,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    id: u64,
    mod_id: u64,
    file_name: String,
    #[serde(default)]
    file_length: u64,
    #[serde(default)]
    download_url: Option<String>,
    #[serde(default)]
    hashes: Vec<CfFileHash>,
}

#[derive(Debug, Clone, Deserialize)]
struct CfFileHash {
    value: String,
    /// `1` = SHA-1, `2` = MD5.
    algo: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMod {
    id: u64,
    name: String,
    #[serde(default)]
    class_id: Option<u32>,
    #[serde(default)]
    links: Option<CfModLinks>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfModLinks {
    #[serde(default)]
    website_url: Option<String>,
}

/// Resolves all CurseForge modpack `manifest.json` entries via the official CurseForge Core API v1.
/// For entries whose authors disabled 3rd-party CurseForge distribution (`downloadUrl == null`),
/// checks Modrinth's official public API by cryptographic SHA-1 so mods officially published on
/// Modrinth download automatically; any genuinely CurseForge-only restricted mods are returned
/// with exact filenames, target folders, SHA-1 hashes, and direct official download page URLs.
pub async fn resolve_curseforge_modpack_files(
    entries: &[CurseForgeFileRef],
    game_dir: &Path,
    api_key: &str,
    downloader: &Downloader,
) -> Result<ResolvedCurseForgeFiles> {
    resolve_curseforge_modpack_files_with_bases(
        CURSEFORGE_API_BASE,
        MODRINTH_API_BASE,
        entries,
        game_dir,
        api_key,
        downloader,
    )
    .await
}

pub(crate) async fn resolve_curseforge_modpack_files_with_bases(
    cf_api_base: &str,
    modrinth_api_base: &str,
    entries: &[CurseForgeFileRef],
    game_dir: &Path,
    api_key: &str,
    downloader: &Downloader,
) -> Result<ResolvedCurseForgeFiles> {
    if entries.is_empty() {
        return Ok(ResolvedCurseForgeFiles::default());
    }

    // Deduplicate entries by file_id while preserving order.
    let mut unique_entries = Vec::with_capacity(entries.len());
    let mut seen_file_ids = HashSet::new();
    for &entry in entries {
        if seen_file_ids.insert(entry.file_id) {
            unique_entries.push(entry);
        }
    }

    let base = cf_api_base.trim_end_matches('/');
    let headers = [("x-api-key", api_key), ("Accept", "application/json")];

    // 1. Batch-fetch file metadata via POST /v1/mods/files (chunks of 100).
    let mut files_by_id: HashMap<u64, CfFile> = HashMap::with_capacity(unique_entries.len());
    let files_url = format!("{base}/mods/files");
    for chunk in unique_entries.chunks(BATCH_CHUNK_SIZE) {
        let ids: Vec<u64> = chunk.iter().map(|e| e.file_id).collect();
        let payload = json!({ "fileIds": ids });
        let resp: CfListResponse<CfFile> = downloader
            .post_json_with_headers(&files_url, &payload, &headers)
            .await?;
        for f in resp.data {
            files_by_id.insert(f.id, f);
        }
    }

    // Fallback: query any individual entry missed by the batch endpoint.
    for entry in &unique_entries {
        if !files_by_id.contains_key(&entry.file_id) {
            let single_url = format!("{base}/mods/{}/files/{}", entry.project_id, entry.file_id);
            if let Ok(resp) = downloader
                .get_json_with_headers::<CfSingleResponse<CfFile>>(&single_url, &headers)
                .await
            {
                files_by_id.insert(resp.data.id, resp.data);
            } else {
                debug!(
                    project_id = entry.project_id,
                    file_id = entry.file_id,
                    "CurseForge file metadata not found via single-file fallback"
                );
            }
        }
    }

    // 2. Batch-fetch parent mod metadata via POST /v1/mods to determine target folder (`classId`)
    //    and human-readable names / website URLs.
    let mut mod_ids: Vec<u64> = unique_entries
        .iter()
        .map(|e| e.project_id)
        .chain(files_by_id.values().map(|f| f.mod_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    mod_ids.sort_unstable();

    let mut mods_by_id: HashMap<u64, CfMod> = HashMap::with_capacity(mod_ids.len());
    let mods_url = format!("{base}/mods");
    for chunk in mod_ids.chunks(BATCH_CHUNK_SIZE) {
        let payload = json!({ "modIds": chunk });
        if let Ok(resp) = downloader
            .post_json_with_headers::<_, CfListResponse<CfMod>>(&mods_url, &payload, &headers)
            .await
        {
            for m in resp.data {
                mods_by_id.insert(m.id, m);
            }
        }
    }

    // 3. For any CurseForge-restricted files (`downloadUrl == null`) that carry a SHA-1 hash,
    //    check Modrinth's official public hash API (`POST /v2/version_files`) in one batch to see
    //    whether the author officially distributes the exact same binary on Modrinth.
    let mut restricted_sha1s: Vec<String> = Vec::new();
    for entry in &unique_entries {
        if let Some(cf_file) = files_by_id.get(&entry.file_id) {
            let has_cf_url = cf_file
                .download_url
                .as_deref()
                .map(|u| !u.trim().is_empty())
                .unwrap_or(false);
            if !has_cf_url {
                if let Some(sha1) = extract_sha1(cf_file) {
                    restricted_sha1s.push(sha1);
                }
            }
        }
    }

    let mut modrinth_by_sha1: HashMap<String, (String, Option<Checksum>, Option<u64>)> =
        HashMap::new();
    if !restricted_sha1s.is_empty() && !modrinth_api_base.trim().is_empty() {
        let mr_url = format!("{}/version_files", modrinth_api_base.trim_end_matches('/'));
        for chunk in restricted_sha1s.chunks(BATCH_CHUNK_SIZE) {
            let payload = json!({
                "hashes": chunk,
                "algorithm": "sha1",
            });
            if let Ok(matched) = downloader
                .post_json::<_, HashMap<String, ModrinthVersion>>(&mr_url, &payload)
                .await
            {
                for (hash_key, ver) in matched {
                    let lower_key = hash_key.to_ascii_lowercase();
                    let chosen_file = ver
                        .files
                        .iter()
                        .find(|f| {
                            f.hashes
                                .sha1
                                .as_deref()
                                .map(|h| h.eq_ignore_ascii_case(&lower_key))
                                .unwrap_or(false)
                        })
                        .or_else(|| ver.primary_file());
                    if let Some(mf) = chosen_file {
                        if !mf.url.trim().is_empty() {
                            let cs = mf
                                .hashes
                                .sha512
                                .clone()
                                .filter(|s| !s.is_empty())
                                .map(Checksum::Sha512)
                                .or_else(|| Some(Checksum::Sha1(lower_key.clone())));
                            modrinth_by_sha1.insert(lower_key, (mf.url.clone(), cs, mf.size));
                        }
                    }
                }
            }
        }
    }

    // 4. Assemble DownloadTasks and remaining ManualCurseForgeMod list.
    let mut out = ResolvedCurseForgeFiles::default();
    for entry in unique_entries {
        let mod_info = mods_by_id.get(&entry.project_id);
        let mod_name = mod_info
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Project #{}", entry.project_id));
        let website_base = mod_info
            .and_then(|m| m.links.as_ref())
            .and_then(|l| l.website_url.as_deref())
            .map(|u| u.trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());

        let Some(cf_file) = files_by_id.get(&entry.file_id) else {
            out.manual_downloads.push(ManualCurseForgeMod {
                project_id: entry.project_id,
                file_id: entry.file_id,
                name: mod_name,
                file_name: None,
                target_dir: "mods".to_string(),
                sha1: None,
                file_length: None,
                download_page_url: build_download_page_url(
                    website_base.as_deref(),
                    entry.project_id,
                    entry.file_id,
                ),
            });
            continue;
        };

        let target_dir = target_subdir_for_class(
            mod_info.and_then(|m| m.class_id),
            &cf_file.file_name,
        );
        let sha1_opt = extract_sha1(cf_file);

        let cf_url = cf_file
            .download_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(encode_cf_download_url);

        if let Some(url) = cf_url {
            let rel_path = format!("{target_dir}/{}", cf_file.file_name);
            let dest = safe_extract_path(game_dir, &rel_path)?;
            out.tasks.push(DownloadTask {
                urls: vec![url],
                dest,
                checksum: sha1_opt.map(Checksum::Sha1),
                label: rel_path,
                expected_size: (cf_file.file_length > 0).then_some(cf_file.file_length),
            });
            continue;
        }

        // Check Modrinth SHA-1 official distribution fallback
        if let Some(ref sha1) = sha1_opt {
            if let Some((mr_url, mr_cs, mr_size)) = modrinth_by_sha1.get(sha1) {
                let rel_path = format!("{target_dir}/{}", cf_file.file_name);
                let dest = safe_extract_path(game_dir, &rel_path)?;
                out.tasks.push(DownloadTask {
                    urls: vec![mr_url.clone()],
                    dest,
                    checksum: mr_cs.clone(),
                    label: rel_path,
                    expected_size: (cf_file.file_length > 0)
                        .then_some(cf_file.file_length)
                        .or(*mr_size),
                });
                out.resolved_via_modrinth += 1;
                continue;
            }
        }

        out.manual_downloads.push(ManualCurseForgeMod {
            project_id: entry.project_id,
            file_id: cf_file.id,
            name: mod_name,
            file_name: Some(cf_file.file_name.clone()),
            target_dir: target_dir.to_string(),
            sha1: sha1_opt,
            file_length: (cf_file.file_length > 0).then_some(cf_file.file_length),
            download_page_url: build_download_page_url(
                website_base.as_deref(),
                entry.project_id,
                cf_file.id,
            ),
        });
    }

    Ok(out)
}

/// Checks each pending mod against `<game_dir>/<target_dir>` and scans `scan_dirs` (typically the
/// user's browser `Downloads` folder) for completed downloads matching by filename, browser duplicate
/// filename (`name (1).jar`), or cryptographic SHA-1, automatically importing them into the right
/// instance subfolder.
///
/// Returns `(report, remaining_items)` so the caller can persist or delete `pending-mods.json`.
pub fn reconcile_pending_mods(
    items: &[ManualCurseForgeMod],
    game_dir: &Path,
    scan_dirs: &[PathBuf],
) -> Result<(PendingModsReport, Vec<ManualCurseForgeMod>)> {
    let valid_scan_dirs: Vec<PathBuf> = scan_dirs
        .iter()
        .filter(|d| d.is_dir())
        .cloned()
        .collect();

    // Collect candidate files from scan directories once per pass.
    let mut candidates: Vec<ScanCandidate> = Vec::new();
    for dir in &valid_scan_dirs {
        let Ok(read) = fs::read_dir(dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if is_temp_download_file(&fname) {
                continue;
            }
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                continue;
            }
            candidates.push(ScanCandidate {
                path,
                file_name: fname,
                size,
                sha1: None,
            });
        }
    }

    // Cache existing target-dir SHA-1s lazily per subdir when needed.
    let mut existing_sha1_by_dir: HashMap<String, HashSet<String>> = HashMap::new();

    let mut statuses = Vec::with_capacity(items.len());
    let mut remaining = Vec::new();
    let mut satisfied = 0usize;
    let mut newly_imported = 0usize;

    for item in items {
        let dest_dir = game_dir.join(&item.target_dir);
        if is_already_installed(item, &dest_dir, &mut existing_sha1_by_dir) {
            satisfied += 1;
            statuses.push(PendingModStatus {
                item: item.clone(),
                installed: true,
                newly_imported: false,
                imported_from: None,
            });
            continue;
        }

        // Try matching a candidate in `scan_dirs`
        if let Some(matched_idx) = find_matching_candidate(item, &mut candidates) {
            let src_path = candidates[matched_idx].path.clone();
            let dest_name = item
                .file_name
                .clone()
                .unwrap_or_else(|| candidates[matched_idx].file_name.clone());
            fs::create_dir_all(&dest_dir).map_err(|e| WmlError::io_path(&dest_dir, e))?;
            let rel_path = format!("{}/{dest_name}", item.target_dir);
            let dest_path = safe_extract_path(game_dir, &rel_path)?;
            let tmp_path = dest_path.with_extension("wml-import.tmp");
            fs::copy(&src_path, &tmp_path).map_err(|e| WmlError::io_path(&tmp_path, e))?;
            if dest_path.exists() {
                let _ = fs::remove_file(&dest_path);
            }
            fs::rename(&tmp_path, &dest_path).map_err(|e| WmlError::io_path(&dest_path, e))?;

            satisfied += 1;
            newly_imported += 1;
            statuses.push(PendingModStatus {
                item: item.clone(),
                installed: true,
                newly_imported: true,
                imported_from: Some(src_path),
            });
            continue;
        }

        remaining.push(item.clone());
        statuses.push(PendingModStatus {
            item: item.clone(),
            installed: false,
            newly_imported: false,
            imported_from: None,
        });
    }

    let report = PendingModsReport {
        total: items.len(),
        satisfied,
        remaining: remaining.len(),
        newly_imported,
        scanned_dirs: valid_scan_dirs,
        statuses,
    };
    Ok((report, remaining))
}

struct ScanCandidate {
    path: PathBuf,
    file_name: String,
    size: u64,
    sha1: Option<String>,
}

fn is_already_installed(
    item: &ManualCurseForgeMod,
    dest_dir: &Path,
    sha1_cache: &mut HashMap<String, HashSet<String>>,
) -> bool {
    if !dest_dir.is_dir() {
        return false;
    }
    if let Some(fname) = &item.file_name {
        let exact = dest_dir.join(fname);
        let disabled = dest_dir.join(format!("{fname}.disabled"));
        for p in [&exact, &disabled] {
            if p.is_file() {
                if let Some(expected_sha1) = &item.sha1 {
                    if let Ok(actual) = sha1_hex_sync(p) {
                        if actual.eq_ignore_ascii_case(expected_sha1) {
                            return true;
                        }
                    }
                } else if fs::metadata(p).map(|m| m.len()).unwrap_or(0) > 0 {
                    return true;
                }
            }
        }
    }
    if let Some(expected_sha1) = &item.sha1 {
        let key = dest_dir.display().to_string();
        let hashes = sha1_cache.entry(key).or_insert_with(|| {
            let mut set = HashSet::new();
            if let Ok(entries) = fs::read_dir(dest_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Ok(h) = sha1_hex_sync(&p) {
                            set.insert(h.to_ascii_lowercase());
                        }
                    }
                }
            }
            set
        });
        if hashes.contains(&expected_sha1.to_ascii_lowercase()) {
            return true;
        }
    }
    false
}

fn find_matching_candidate(
    item: &ManualCurseForgeMod,
    candidates: &mut [ScanCandidate],
) -> Option<usize> {
    // 1. Filename match (exact or browser duplicate like `mod (1).jar`), verified by SHA-1 when known.
    if let Some(expected_name) = &item.file_name {
        for (idx, cand) in candidates.iter_mut().enumerate() {
            if filename_matches_with_browser_copy(&cand.file_name, expected_name) {
                if let Some(expected_sha1) = &item.sha1 {
                    if candidate_sha1(cand)
                        .map(|h| h.eq_ignore_ascii_case(expected_sha1))
                        .unwrap_or(false)
                    {
                        return Some(idx);
                    }
                } else {
                    return Some(idx);
                }
            }
        }
    }

    // 2. Cryptographic SHA-1 match (filtering by file_length first when known so we never hash unrelated huge files).
    if let Some(expected_sha1) = &item.sha1 {
        for (idx, cand) in candidates.iter_mut().enumerate() {
            if let Some(expected_len) = item.file_length {
                if cand.size != expected_len {
                    continue;
                }
            } else {
                let lower = cand.file_name.to_ascii_lowercase();
                if !lower.ends_with(".jar") && !lower.ends_with(".zip") {
                    continue;
                }
            }
            if candidate_sha1(cand)
                .map(|h| h.eq_ignore_ascii_case(expected_sha1))
                .unwrap_or(false)
            {
                return Some(idx);
            }
        }
    }

    None
}

fn candidate_sha1(cand: &mut ScanCandidate) -> Option<&str> {
    if cand.sha1.is_none() {
        cand.sha1 = sha1_hex_sync(&cand.path)
            .ok()
            .map(|h| h.to_ascii_lowercase());
    }
    cand.sha1.as_deref()
}

/// Checks if `actual` matches `expected` either identically or with a browser duplicate suffix
/// such as `foo (1).jar` or `foo (2).zip`.
fn filename_matches_with_browser_copy(actual: &str, expected: &str) -> bool {
    if actual.eq_ignore_ascii_case(expected) {
        return true;
    }
    let Some((exp_stem, exp_ext)) = split_last_ext(expected) else {
        return false;
    };
    let Some((act_stem, act_ext)) = split_last_ext(actual) else {
        return false;
    };
    if !act_ext.eq_ignore_ascii_case(exp_ext) {
        return false;
    }
    let Some(rest) = act_stem.strip_prefix(exp_stem) else {
        // Try case-insensitive stem prefix
        if act_stem.len() > exp_stem.len()
            && act_stem[..exp_stem.len()].eq_ignore_ascii_case(exp_stem)
        {
            return is_browser_copy_suffix(&act_stem[exp_stem.len()..]);
        }
        return false;
    };
    is_browser_copy_suffix(rest)
}

fn split_last_ext(name: &str) -> Option<(&str, &str)> {
    let dot = name.rfind('.')?;
    Some((&name[..dot], &name[dot + 1..]))
}

fn is_browser_copy_suffix(suffix: &str) -> bool {
    let trimmed = suffix.trim();
    if let Some(inner) = trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit());
    }
    false
}

fn is_temp_download_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".crdownload")
        || lower.ends_with(".part")
        || lower.ends_with(".tmp")
        || lower.ends_with(".download")
        || lower.ends_with(".opdownload")
}

fn extract_sha1(cf_file: &CfFile) -> Option<String> {
    cf_file
        .hashes
        .iter()
        .find(|h| h.algo == 1 && !h.value.trim().is_empty())
        .map(|h| h.value.trim().to_ascii_lowercase())
}

fn build_download_page_url(website_base: Option<&str>, project_id: u64, file_id: u64) -> String {
    match website_base {
        Some(wb) => format!("{wb}/download/{file_id}"),
        None => format!("https://www.curseforge.com/projects/{project_id}/files/{file_id}"),
    }
}

fn target_subdir_for_class(class_id: Option<u32>, file_name: &str) -> &'static str {
    match class_id {
        Some(CF_CLASS_MODS) => "mods",
        Some(CF_CLASS_RESOURCE_PACKS) => "resourcepacks",
        Some(CF_CLASS_SHADER_PACKS) => "shaderpacks",
        Some(CF_CLASS_DATA_PACKS) => {
            if file_name.to_ascii_lowercase().ends_with(".jar") {
                "mods"
            } else {
                "datapacks"
            }
        }
        _ => "mods",
    }
}

fn encode_cf_download_url(raw: &str) -> String {
    raw.replace(' ', "%20")
        .replace('[', "%5B")
        .replace(']', "%5D")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::DownloadConfig;
    use sha1::{Digest, Sha1};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn resolves_curseforge_api_key_priority_without_hardcoding() {
        assert_eq!(
            resolve_curseforge_api_key_with_embedded(Some("cfg"), Some("env"), Some("emb"))
                .as_deref(),
            Some("env")
        );
        assert_eq!(
            resolve_curseforge_api_key_with_embedded(Some("cfg"), Some("  "), Some("emb"))
                .as_deref(),
            Some("cfg")
        );
        assert_eq!(
            resolve_curseforge_api_key_with_embedded(None, None, Some("emb")).as_deref(),
            Some("emb")
        );
        assert_eq!(
            resolve_curseforge_api_key_with_embedded(None, None, None),
            None
        );
    }

    #[tokio::test]
    async fn resolves_batch_files_uses_modrinth_sha1_fallback_and_reports_restricted_mods() {
        let cf_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock cf api");
        let cf_addr = cf_listener.local_addr().unwrap();

        let mr_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock modrinth api");
        let mr_addr = mr_listener.local_addr().unwrap();

        let cf_server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = cf_listener.accept().expect("accept");
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.to_ascii_lowercase().contains("x-api-key: test-secret-key"),
                    "missing x-api-key header in request:\n{req}"
                );

                let body = if req.starts_with("POST /mods/files ") {
                    serde_json::json!({
                        "data": [
                            {
                                "id": 1001,
                                "modId": 10,
                                "fileName": "my mod [1.21].jar",
                                "fileLength": 4096,
                                "downloadUrl": "https://edge.forgecdn.net/files/10/1001/my mod [1.21].jar",
                                "hashes": [
                                    { "value": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "algo": 1 },
                                    { "value": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "algo": 2 }
                                ]
                            },
                            {
                                "id": 1002,
                                "modId": 20,
                                "fileName": "fancy-pack.zip",
                                "fileLength": 8192,
                                "downloadUrl": "https://edge.forgecdn.net/files/20/1002/fancy-pack.zip",
                                "hashes": []
                            },
                            {
                                "id": 1003,
                                "modId": 30,
                                "fileName": "restricted-only-cf.jar",
                                "fileLength": 2048,
                                "downloadUrl": null,
                                "hashes": [
                                    { "value": "cccccccccccccccccccccccccccccccccccccccc", "algo": 1 }
                                ]
                            },
                            {
                                "id": 1004,
                                "modId": 40,
                                "fileName": "mirrored-on-modrinth.jar",
                                "fileLength": 3072,
                                "downloadUrl": null,
                                "hashes": [
                                    { "value": "dddddddddddddddddddddddddddddddddddddddd", "algo": 1 }
                                ]
                            }
                        ]
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "data": [
                            {
                                "id": 10,
                                "name": "My Mod",
                                "classId": 6,
                                "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/my-mod" }
                            },
                            {
                                "id": 20,
                                "name": "Fancy Pack",
                                "classId": 12,
                                "links": { "websiteUrl": "https://www.curseforge.com/minecraft/texture-packs/fancy-pack" }
                            },
                            {
                                "id": 30,
                                "name": "Restricted Only CF",
                                "classId": 6,
                                "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/restricted-cf" }
                            },
                            {
                                "id": 40,
                                "name": "Mirrored On Modrinth",
                                "classId": 6,
                                "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/mirrored-mr" }
                            }
                        ]
                    })
                    .to_string()
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        let mr_server = std::thread::spawn(move || {
            let (mut stream, _) = mr_listener.accept().expect("accept mr");
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = serde_json::json!({
                "dddddddddddddddddddddddddddddddddddddddd": {
                    "id": "ver123",
                    "project_id": "proj123",
                    "version_number": "1.0.0",
                    "version_type": "release",
                    "files": [
                        {
                            "url": "https://cdn.modrinth.com/data/proj123/versions/ver123/mirrored-on-modrinth.jar",
                            "filename": "mirrored-on-modrinth.jar",
                            "primary": true,
                            "size": 3072,
                            "hashes": {
                                "sha1": "dddddddddddddddddddddddddddddddddddddddd"
                            }
                        }
                    ],
                    "dependencies": []
                }
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        });

        let dl = Downloader::with_config(DownloadConfig::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entries = vec![
            CurseForgeFileRef { project_id: 10, file_id: 1001 },
            CurseForgeFileRef { project_id: 20, file_id: 1002 },
            CurseForgeFileRef { project_id: 30, file_id: 1003 },
            CurseForgeFileRef { project_id: 40, file_id: 1004 },
            CurseForgeFileRef { project_id: 10, file_id: 1001 }, // duplicate
        ];

        let resolved = resolve_curseforge_modpack_files_with_bases(
            &format!("http://{cf_addr}"),
            &format!("http://{mr_addr}"),
            &entries,
            dir.path(),
            "test-secret-key",
            &dl,
        )
        .await
        .expect("resolve cf files");

        assert_eq!(resolved.tasks.len(), 3);
        assert_eq!(resolved.resolved_via_modrinth, 1);
        assert_eq!(resolved.tasks[0].label, "mods/my mod [1.21].jar");
        assert_eq!(
            resolved.tasks[0].urls[0],
            "https://edge.forgecdn.net/files/10/1001/my%20mod%20%5B1.21%5D.jar"
        );
        assert_eq!(resolved.tasks[1].label, "resourcepacks/fancy-pack.zip");
        assert_eq!(resolved.tasks[2].label, "mods/mirrored-on-modrinth.jar");
        assert!(resolved.tasks[2].urls[0].contains("cdn.modrinth.com"));

        assert_eq!(resolved.manual_downloads.len(), 1);
        let manual = &resolved.manual_downloads[0];
        assert_eq!(manual.name, "Restricted Only CF");
        assert_eq!(manual.file_name.as_deref(), Some("restricted-only-cf.jar"));
        assert_eq!(manual.target_dir, "mods");
        assert_eq!(
            manual.sha1.as_deref(),
            Some("cccccccccccccccccccccccccccccccccccccccc")
        );
        assert_eq!(
            manual.download_page_url,
            "https://www.curseforge.com/minecraft/mc-mods/restricted-cf/download/1003"
        );

        cf_server.join().unwrap();
        mr_server.join().unwrap();
    }

    #[test]
    fn reconciles_pending_mods_from_downloads_dir_with_browser_copy_and_sha1() {
        let tmp = tempfile::tempdir().unwrap();
        let game_dir = tmp.path().join("game");
        let downloads_dir = tmp.path().join("downloads");
        fs::create_dir_all(&game_dir).unwrap();
        fs::create_dir_all(&downloads_dir).unwrap();

        let bytes_a = b"jar-payload-alpha";
        let sha1_a = format!("{:x}", Sha1::digest(bytes_a));
        // Simulate browser renaming duplicate download to `alpha (1).jar`
        fs::write(downloads_dir.join("alpha (1).jar"), bytes_a).unwrap();
        // Simulate incomplete download that MUST be ignored
        fs::write(downloads_dir.join("beta.jar.crdownload"), b"partial").unwrap();

        let items = vec![
            ManualCurseForgeMod {
                project_id: 1,
                file_id: 101,
                name: "Alpha Mod".into(),
                file_name: Some("alpha.jar".into()),
                target_dir: "mods".into(),
                sha1: Some(sha1_a),
                file_length: Some(bytes_a.len() as u64),
                download_page_url: "https://www.curseforge.com/minecraft/mc-mods/alpha/download/101".into(),
            },
            ManualCurseForgeMod {
                project_id: 2,
                file_id: 102,
                name: "Beta Pack".into(),
                file_name: Some("beta.zip".into()),
                target_dir: "resourcepacks".into(),
                sha1: None,
                file_length: None,
                download_page_url: "https://www.curseforge.com/minecraft/texture-packs/beta/download/102".into(),
            },
        ];

        let (report, remaining) =
            reconcile_pending_mods(&items, &game_dir, &[downloads_dir.clone()]).unwrap();
        assert_eq!(report.total, 2);
        assert_eq!(report.satisfied, 1);
        assert_eq!(report.newly_imported, 1);
        assert_eq!(report.remaining, 1);
        assert!(game_dir.join("mods").join("alpha.jar").is_file());
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "Beta Pack");

        // Now drop beta.zip into downloads and reconcile again
        fs::write(downloads_dir.join("beta.zip"), b"zip-payload-beta").unwrap();
        let (report2, remaining2) =
            reconcile_pending_mods(&remaining, &game_dir, &[downloads_dir]).unwrap();
        assert_eq!(report2.satisfied, 1);
        assert_eq!(report2.remaining, 0);
        assert!(remaining2.is_empty());
        assert!(game_dir.join("resourcepacks").join("beta.zip").is_file());

        // Saving empty PendingModsFile removes pending-mods.json cleanly
        let pending_path = game_dir.join(PENDING_MODS_FILE);
        PendingModsFile {
            schema_version: PENDING_MODS_SCHEMA_VERSION,
            modpack_name: Some("Pack".into()),
            items: remaining,
        }
        .save_or_remove(&pending_path)
        .unwrap();
        assert!(pending_path.is_file());

        PendingModsFile {
            schema_version: PENDING_MODS_SCHEMA_VERSION,
            modpack_name: Some("Pack".into()),
            items: remaining2,
        }
        .save_or_remove(&pending_path)
        .unwrap();
        assert!(!pending_path.exists());
    }
}
