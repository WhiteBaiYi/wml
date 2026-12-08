use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::config::StoragePaths;
use crate::download::sha1_hex_sync;
use crate::error::{Result, WmlError};
use crate::minecraft::{Instance, LoaderKind};
use crate::mods::{compute_file_sha512, ModSource, ModsMetadata};
use crate::protocol::CoreNotice;

pub const MRPACK_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct MrpackExportOptions {
    pub output_path: PathBuf,
    pub name: Option<String>,
    pub pack_version: String,
    pub summary: Option<String>,
    pub include_local: bool,
    pub include_saves: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MrpackExportReport {
    pub instance: String,
    pub output_path: PathBuf,
    pub name: String,
    pub pack_version: String,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_version: Option<String>,
    pub indexed_files: usize,
    pub override_files: usize,
    pub excluded_files: usize,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<CoreNotice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportModrinthIndex {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    files: Vec<ExportModrinthFile>,
    dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportModrinthFile {
    path: String,
    hashes: ExportModrinthHashes,
    env: ExportModrinthEnv,
    downloads: Vec<String>,
    file_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportModrinthHashes {
    sha1: String,
    sha512: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportModrinthEnv {
    client: String,
    server: String,
}

/// Exports an instance as a standard Modrinth `.mrpack` (formatVersion 1) archive.
///
/// - Modrinth-tracked mods/resourcepacks/shaderpacks with known download URLs go into `modrinth.index.json` `files[]`.
/// - Configuration files (`config/`, `options.txt`, `servers.dat`) go into `overrides/`.
/// - Local/untracked mods & packs are added to `overrides/` only when `include_local` is true.
/// - World saves (`saves/`) are excluded unless `include_saves` is explicitly true.
/// - Logs, caches, natives, crash reports, metadata, client JARs, and any credentials are always excluded.
pub fn export_mrpack(
    instance: &Instance,
    paths: &StoragePaths,
    global_isolate: bool,
    opts: &MrpackExportOptions,
) -> Result<MrpackExportReport> {
    let instance_dir = instance.instance_dir(paths);
    let game_dir = instance.game_dir(paths, global_isolate);
    if !game_dir.is_dir() {
        return Err(WmlError::Modpack(format!(
            "Instance game directory '{}' does not exist",
            game_dir.display()
        )));
    }

    let pack_name = opts
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&instance.name)
        .to_string();
    let pack_version = if opts.pack_version.trim().is_empty() {
        "1.0.0".to_string()
    } else {
        opts.pack_version.trim().to_string()
    };
    let summary = opts
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut dependencies = BTreeMap::new();
    dependencies.insert("minecraft".to_string(), instance.minecraft_version.clone());
    if let Some(loader_ver) = &instance.loader_version {
        let loader_key = match instance.loader {
            LoaderKind::Vanilla => None,
            LoaderKind::Fabric => Some("fabric-loader"),
            LoaderKind::Quilt => Some("quilt-loader"),
            LoaderKind::Forge => Some("forge"),
            LoaderKind::NeoForge => Some("neoforge"),
        };
        if let Some(key) = loader_key {
            dependencies.insert(key.to_string(), loader_ver.clone());
        }
    }

    let mut indexed_files: Vec<ExportModrinthFile> = Vec::new();
    let mut indexed_rel_paths: HashSet<String> = HashSet::new();
    let mut notices: Vec<CoreNotice> = Vec::new();
    let mut skipped_local_count = 0usize;

    // Collect Modrinth-indexed items from mods, resourcepacks, and shaderpacks metadata.
    let meta_specs = [
        ("mods", "mods-meta.json", true),
        ("resourcepacks", "resourcepacks-meta.json", false),
        ("shaderpacks", "shaderpacks-meta.json", false),
    ];
    for (subdir, meta_file, is_mod) in meta_specs {
        let dir = game_dir.join(subdir);
        if !dir.is_dir() {
            continue;
        }
        let meta = ModsMetadata::load(&instance_dir.join(meta_file))?;
        for rec in &meta.mods {
            if rec.source != ModSource::Modrinth {
                continue;
            }
            let Some(url) = rec.download_url.as_deref().filter(|u| !u.trim().is_empty()) else {
                continue;
            };
            let file_path = dir.join(&rec.filename);
            if !file_path.is_file() {
                continue;
            }
            let rel_path = format!("{subdir}/{}", rec.filename);
            let sha1 = match &rec.sha1 {
                Some(h) if !h.trim().is_empty() => h.clone(),
                _ => sha1_hex_sync(&file_path)?,
            };
            let sha512 = if !rec.sha512.trim().is_empty() {
                rec.sha512.clone()
            } else {
                compute_file_sha512(&file_path)?
            };
            let file_size = rec
                .file_size
                .unwrap_or_else(|| fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0));

            indexed_rel_paths.insert(rel_path.to_ascii_lowercase());
            indexed_files.push(ExportModrinthFile {
                path: rel_path,
                hashes: ExportModrinthHashes { sha1, sha512 },
                env: ExportModrinthEnv {
                    client: "required".to_string(),
                    server: if is_mod {
                        "required".to_string()
                    } else {
                        "unsupported".to_string()
                    },
                },
                downloads: vec![url.to_string()],
                file_size,
            });
        }
    }
    indexed_files.sort_by(|a, b| a.path.cmp(&b.path));

    // Collect override files from game_dir while enforcing strict exclusion rules.
    let client_jar_lower = format!("{}.jar", instance.minecraft_version).to_ascii_lowercase();
    let mut override_entries: Vec<(PathBuf, String)> = Vec::new();
    let mut excluded_files = 0usize;

    for entry in WalkDir::new(&game_dir).into_iter().filter_map(|e| e.ok()) {
        let abs = entry.path();
        if !abs.is_file() {
            continue;
        }
        let Ok(rel) = abs.strip_prefix(&game_dir) else {
            continue;
        };
        let rel_unix = rel.to_string_lossy().replace('\\', "/");
        let rel_lower = rel_unix.to_ascii_lowercase();

        // Already represented in `modrinth.index.json` `files[]`
        if indexed_rel_paths.contains(&rel_lower) {
            continue;
        }

        if is_always_excluded(&rel_lower, &client_jar_lower) {
            excluded_files += 1;
            continue;
        }

        // Saves excluded by default unless `--include-saves` is set
        if rel_lower.starts_with("saves/") {
            if opts.include_saves {
                override_entries.push((abs.to_path_buf(), format!("overrides/{rel_unix}")));
            } else {
                excluded_files += 1;
            }
            continue;
        }

        // Local untracked mods / resourcepacks / shaderpacks require `--include-local`
        let is_local_content = rel_lower.starts_with("mods/")
            || rel_lower.starts_with("resourcepacks/")
            || rel_lower.starts_with("shaderpacks/");
        if is_local_content {
            if opts.include_local {
                override_entries.push((abs.to_path_buf(), format!("overrides/{rel_unix}")));
            } else {
                excluded_files += 1;
                skipped_local_count += 1;
            }
            continue;
        }

        // Standard exportable overrides (`config/`, `defaultconfigs/`, `options.txt`, `servers.dat`, etc.)
        if is_standard_override(&rel_lower) || opts.include_local {
            override_entries.push((abs.to_path_buf(), format!("overrides/{rel_unix}")));
        } else {
            excluded_files += 1;
        }
    }

    override_entries.sort_by(|a, b| a.1.cmp(&b.1));

    if skipped_local_count > 0 {
        notices.push(
            CoreNotice::info("mrpack_local_files_skipped")
                .with_param("count", skipped_local_count.to_string()),
        );
    }

    let index_doc = ExportModrinthIndex {
        format_version: MRPACK_FORMAT_VERSION,
        game: "minecraft".to_string(),
        version_id: pack_version.clone(),
        name: pack_name.clone(),
        summary,
        files: indexed_files,
        dependencies,
    };
    let index_json = serde_json::to_vec_pretty(&index_doc)
        .map_err(|e| WmlError::json("serializing modrinth.index.json", e))?;

    let dest = &opts.output_path;
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
    }
    let tmp_dest = dest.with_extension("mrpack.tmp");
    let file = File::create(&tmp_dest).map_err(|e| WmlError::io_path(&tmp_dest, e))?;
    let mut writer = ZipWriter::new(file);
    let zip_opts =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    writer
        .start_file("modrinth.index.json", zip_opts)
        .map_err(|e| WmlError::Archive {
            context: dest.display().to_string(),
            message: e.to_string(),
        })?;
    writer
        .write_all(&index_json)
        .map_err(|e| WmlError::io_path(&tmp_dest, e))?;

    for (abs_path, archive_path) in &override_entries {
        writer
            .start_file(archive_path, zip_opts)
            .map_err(|e| WmlError::Archive {
                context: dest.display().to_string(),
                message: e.to_string(),
            })?;
        let bytes = fs::read(abs_path).map_err(|e| WmlError::io_path(abs_path, e))?;
        writer
            .write_all(&bytes)
            .map_err(|e| WmlError::io_path(&tmp_dest, e))?;
    }

    writer.finish().map_err(|e| WmlError::Archive {
        context: dest.display().to_string(),
        message: e.to_string(),
    })?;
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp_dest, dest).map_err(|e| WmlError::io_path(dest, e))?;

    let size_bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);

    Ok(MrpackExportReport {
        instance: instance.name.clone(),
        output_path: dest.clone(),
        name: pack_name,
        pack_version,
        minecraft_version: instance.minecraft_version.clone(),
        loader: instance.loader,
        loader_version: instance.loader_version.clone(),
        indexed_files: index_doc.files.len(),
        override_files: override_entries.len(),
        excluded_files,
        size_bytes,
        notices,
    })
}

fn is_always_excluded(rel_lower: &str, client_jar_lower: &str) -> bool {
    let first_seg = rel_lower.split('/').next().unwrap_or("");
    if matches!(
        first_seg,
        "logs"
            | "crash-reports"
            | "natives"
            | "backups"
            | ".fabric"
            | ".quilt"
            | ".cache"
            | "cache"
            | "downloads"
            | "libraries"
            | "assets"
            | "runtimes"
            | "versions"
            | "screenshots"
            | "debug"
            | "remapped_mods"
            | ".mixin.out"
    ) {
        return true;
    }

    if rel_lower == client_jar_lower
        || matches!(
            rel_lower,
            "version.json"
                | "version.json.bak"
                | "instance.toml"
                | "mods-meta.json"
                | "resourcepacks-meta.json"
                | "shaderpacks-meta.json"
                | "instances.json"
                | "state.json"
                | "config.toml"
                | "accounts.json"
                | "credentials.enc"
                | "vault.key"
                | "usercache.json"
                | "usernamecache.json"
                | "realms_persistence.json"
                | "launcher_accounts.json"
                | "launcher_profiles.json"
        )
    {
        return true;
    }

    rel_lower.ends_with(".disabled")
        || rel_lower.ends_with(".part")
        || rel_lower.ends_with(".tmp")
        || rel_lower.ends_with(".log")
        || rel_lower.ends_with(".log.gz")
        || rel_lower.ends_with(".enc")
        || rel_lower.ends_with(".key")
}

fn is_standard_override(rel_lower: &str) -> bool {
    rel_lower.starts_with("config/")
        || rel_lower.starts_with("defaultconfigs/")
        || rel_lower.starts_with("kubejs/")
        || rel_lower.starts_with("scripts/")
        || rel_lower == "options.txt"
        || rel_lower == "servers.dat"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minecraft::InstallState;
    use crate::mods::ModMetaEntry;
    use chrono::Utc;
    use std::io::Read;
    use zip::ZipArchive;

    #[test]
    fn exports_standard_mrpack_with_index_overrides_and_strict_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = StoragePaths::resolve(Some(tmp.path())).unwrap();
        paths.ensure_base_dirs().unwrap();

        let inst = Instance {
            id: 1,
            name: "fabric-pack".into(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "1.21.4".into(),
            loader: LoaderKind::Fabric,
            loader_version: Some("0.16.10".into()),
            version_id: "fabric-loader-0.16.10-1.21.4".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        };
        let inst_dir = inst.instance_dir(&paths);
        fs::create_dir_all(inst_dir.join("mods")).unwrap();
        fs::create_dir_all(inst_dir.join("config")).unwrap();
        fs::create_dir_all(inst_dir.join("logs")).unwrap();
        fs::create_dir_all(inst_dir.join("saves/world1")).unwrap();

        // Modrinth-tracked mod
        let sodium_jar = inst_dir.join("mods/sodium.jar");
        fs::write(&sodium_jar, b"sodium-bytes").unwrap();
        let sodium_sha512 = compute_file_sha512(&sodium_jar).unwrap();
        let mut meta = ModsMetadata::default();
        meta.upsert(ModMetaEntry {
            filename: "sodium.jar".into(),
            source: ModSource::Modrinth,
            project_id: Some("AANobbMI".into()),
            slug: Some("sodium".into()),
            name: Some("Sodium".into()),
            version_id: Some("ver1".into()),
            version_number: Some("0.6.0".into()),
            sha512: sodium_sha512.clone(),
            sha1: None,
            download_url: Some("https://cdn.modrinth.com/data/AANobbMI/versions/ver1/sodium.jar".into()),
            file_size: Some(12),
        });
        meta.save(&inst_dir.join("mods-meta.json")).unwrap();

        // Local untracked mod + config + excluded logs/saves/secrets
        fs::write(inst_dir.join("mods/local-only.jar"), b"local-mod").unwrap();
        fs::write(inst_dir.join("config/sodium-options.json"), b"{}").unwrap();
        fs::write(inst_dir.join("logs/latest.log"), b"log line").unwrap();
        fs::write(inst_dir.join("saves/world1/level.dat"), b"world").unwrap();
        fs::write(inst_dir.join("version.json"), b"{}").unwrap();
        fs::write(inst_dir.join("1.21.4.jar"), b"client").unwrap();
        fs::write(inst_dir.join("credentials.enc"), b"secret").unwrap();

        // 1. Default export (exclude local mods & saves)
        let out_default = tmp.path().join("out-default.mrpack");
        let report1 = export_mrpack(
            &inst,
            &paths,
            true,
            &MrpackExportOptions {
                output_path: out_default.clone(),
                name: Some("My Pack".into()),
                pack_version: "1.2.0".into(),
                summary: Some("Test summary".into()),
                include_local: false,
                include_saves: false,
            },
        )
        .unwrap();
        assert_eq!(report1.indexed_files, 1);
        assert_eq!(report1.override_files, 1);
        assert_eq!(report1.notices.len(), 1);
        assert_eq!(report1.notices[0].code, "mrpack_local_files_skipped");

        let mut zip1 = ZipArchive::new(File::open(&out_default).unwrap()).unwrap();
        let mut idx_text = String::new();
        zip1.by_name("modrinth.index.json")
            .unwrap()
            .read_to_string(&mut idx_text)
            .unwrap();
        let idx: ExportModrinthIndex = serde_json::from_str(&idx_text).unwrap();
        assert_eq!(idx.format_version, 1);
        assert_eq!(idx.game, "minecraft");
        assert_eq!(idx.name, "My Pack");
        assert_eq!(idx.version_id, "1.2.0");
        assert_eq!(idx.dependencies.get("minecraft").map(String::as_str), Some("1.21.4"));
        assert_eq!(idx.dependencies.get("fabric-loader").map(String::as_str), Some("0.16.10"));
        assert_eq!(idx.files.len(), 1);
        assert_eq!(idx.files[0].path, "mods/sodium.jar");
        assert_eq!(idx.files[0].hashes.sha512, sodium_sha512);
        assert!(!idx.files[0].hashes.sha1.is_empty());
        assert!(zip1.by_name("overrides/config/sodium-options.json").is_ok());
        assert!(zip1.by_name("overrides/mods/local-only.jar").is_err());
        assert!(zip1.by_name("overrides/logs/latest.log").is_err());
        assert!(zip1.by_name("overrides/saves/world1/level.dat").is_err());
        assert!(zip1.by_name("overrides/credentials.enc").is_err());
        assert!(zip1.by_name("overrides/1.21.4.jar").is_err());

        // 2. Export with --include-local and --include-saves
        let out_full = tmp.path().join("out-full.mrpack");
        let report2 = export_mrpack(
            &inst,
            &paths,
            true,
            &MrpackExportOptions {
                output_path: out_full.clone(),
                name: None,
                pack_version: "1.0.0".into(),
                summary: None,
                include_local: true,
                include_saves: true,
            },
        )
        .unwrap();
        assert_eq!(report2.indexed_files, 1);
        assert_eq!(report2.override_files, 3);
        let mut zip2 = ZipArchive::new(File::open(&out_full).unwrap()).unwrap();
        assert!(zip2.by_name("overrides/mods/local-only.jar").is_ok());
        assert!(zip2.by_name("overrides/saves/world1/level.dat").is_ok());
        assert!(zip2.by_name("overrides/logs/latest.log").is_err());
        assert!(zip2.by_name("overrides/credentials.enc").is_err());
    }
}
