use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::debug;

use crate::download::{Checksum, DownloadTask, Downloader};
use crate::error::Result;
use crate::modpack::archive::safe_extract_path;

/// Official CurseForge Core API v1 endpoint.
pub const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com/v1";

const BATCH_CHUNK_SIZE: usize = 100;

/// CurseForge Minecraft `classId` values used to route downloaded files into the right folder.
const CF_CLASS_MODS: u32 = 6;
const CF_CLASS_RESOURCE_PACKS: u32 = 12;
const CF_CLASS_SHADER_PACKS: u32 = 6552;
const CF_CLASS_DATA_PACKS: u32 = 6945;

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

/// A single entry from a CurseForge modpack's `manifest.json` `files[]` list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurseForgeFileRef {
    pub project_id: u64,
    pub file_id: u64,
}

/// Represents a CurseForge modpack entry that could not be auto-downloaded (most commonly because
/// the mod author disabled 3rd-party distribution, making `downloadUrl` null in the official API).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualCurseForgeMod {
    pub project_id: u64,
    pub file_id: u64,
    pub name: String,
    pub file_name: Option<String>,
    pub target_dir: String,
    pub download_page_url: String,
}

/// Resolution result for a CurseForge modpack's file list.
#[derive(Debug, Default)]
pub struct ResolvedCurseForgeFiles {
    pub tasks: Vec<DownloadTask>,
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

/// Resolves all CurseForge modpack `manifest.json` entries via the official CurseForge Core API v1,
/// returning ready-to-download [`DownloadTask`]s (with SHA-1 & exact sizes) plus any restricted
/// entries whose authors disabled 3rd-party distribution.
pub async fn resolve_curseforge_modpack_files(
    entries: &[CurseForgeFileRef],
    game_dir: &Path,
    api_key: &str,
    downloader: &Downloader,
) -> Result<ResolvedCurseForgeFiles> {
    resolve_curseforge_modpack_files_with_base(
        CURSEFORGE_API_BASE,
        entries,
        game_dir,
        api_key,
        downloader,
    )
    .await
}

pub(crate) async fn resolve_curseforge_modpack_files_with_base(
    api_base: &str,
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

    let base = api_base.trim_end_matches('/');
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
    //    and human-readable names / website URLs for any manually distributed files.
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

    // 3. Assemble DownloadTasks and ManualCurseForgeMod list.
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
            let download_page_url = match website_base {
                Some(ref wb) => format!("{wb}/files/{}", entry.file_id),
                None => format!(
                    "https://www.curseforge.com/projects/{}/files/{}",
                    entry.project_id, entry.file_id
                ),
            };
            out.manual_downloads.push(ManualCurseForgeMod {
                project_id: entry.project_id,
                file_id: entry.file_id,
                name: mod_name,
                file_name: None,
                target_dir: "mods".to_string(),
                download_page_url,
            });
            continue;
        };

        let target_dir = target_subdir_for_class(
            mod_info.and_then(|m| m.class_id),
            &cf_file.file_name,
        );

        let sanitized_url = cf_file
            .download_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(encode_cf_download_url);

        match sanitized_url {
            Some(url) => {
                let rel_path = format!("{target_dir}/{}", cf_file.file_name);
                let dest = safe_extract_path(game_dir, &rel_path)?;
                let checksum = cf_file
                    .hashes
                    .iter()
                    .find(|h| h.algo == 1 && !h.value.trim().is_empty())
                    .map(|h| Checksum::Sha1(h.value.trim().to_string()));
                out.tasks.push(DownloadTask {
                    urls: vec![url],
                    dest,
                    checksum,
                    label: rel_path,
                    expected_size: (cf_file.file_length > 0).then_some(cf_file.file_length),
                });
            }
            None => {
                let download_page_url = match website_base {
                    Some(ref wb) => format!("{wb}/files/{}", cf_file.id),
                    None => format!(
                        "https://www.curseforge.com/projects/{}/files/{}",
                        entry.project_id, cf_file.id
                    ),
                };
                out.manual_downloads.push(ManualCurseForgeMod {
                    project_id: entry.project_id,
                    file_id: cf_file.id,
                    name: mod_name,
                    file_name: Some(cf_file.file_name.clone()),
                    target_dir: target_dir.to_string(),
                    download_page_url,
                });
            }
        }
    }

    Ok(out)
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
    async fn resolves_batch_files_routes_by_class_and_reports_restricted_mods() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock cf api");
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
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
                                "fileName": "restricted-mod.jar",
                                "fileLength": 2048,
                                "downloadUrl": null,
                                "hashes": []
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
                                "name": "Restricted Mod",
                                "classId": 6,
                                "links": { "websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/restricted-mod" }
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

        let dl = Downloader::with_config(DownloadConfig::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let entries = vec![
            CurseForgeFileRef { project_id: 10, file_id: 1001 },
            CurseForgeFileRef { project_id: 20, file_id: 1002 },
            CurseForgeFileRef { project_id: 30, file_id: 1003 },
            // Duplicate file_id should be deduplicated
            CurseForgeFileRef { project_id: 10, file_id: 1001 },
        ];

        let resolved = resolve_curseforge_modpack_files_with_base(
            &format!("http://{addr}"),
            &entries,
            dir.path(),
            "test-secret-key",
            &dl,
        )
        .await
        .expect("resolve cf files");

        assert_eq!(resolved.tasks.len(), 2);
        assert_eq!(resolved.tasks[0].label, "mods/my mod [1.21].jar");
        assert_eq!(
            resolved.tasks[0].urls[0],
            "https://edge.forgecdn.net/files/10/1001/my%20mod%20%5B1.21%5D.jar"
        );
        assert_eq!(resolved.tasks[0].expected_size, Some(4096));
        assert_eq!(
            resolved.tasks[0].checksum.as_ref().map(|c| c.expected()),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );

        assert_eq!(resolved.tasks[1].label, "resourcepacks/fancy-pack.zip");
        assert_eq!(resolved.tasks[1].expected_size, Some(8192));

        assert_eq!(resolved.manual_downloads.len(), 1);
        let manual = &resolved.manual_downloads[0];
        assert_eq!(manual.name, "Restricted Mod");
        assert_eq!(manual.file_name.as_deref(), Some("restricted-mod.jar"));
        assert_eq!(manual.target_dir, "mods");
        assert_eq!(
            manual.download_page_url,
            "https://www.curseforge.com/minecraft/mc-mods/restricted-mod/files/1003"
        );

        server.join().unwrap();
    }
}
