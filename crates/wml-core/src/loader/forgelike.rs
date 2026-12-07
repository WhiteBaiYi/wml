use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use regex::Regex;
use serde::Deserialize;
use tokio::process::Command;
use tracing::{debug, info};
use zip::ZipArchive;

use crate::config::{JavaPreference, StoragePaths};
use crate::download::{sha1_hex_sync, DownloadTask, Downloader, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::events::{format_bytes, format_speed, EventSink, EventSinkExt, SpinnerGuard};
use crate::launch::{resolve_java_smart, JavaResolveRequest};
use crate::loader::fabric::LoaderVersionSummary;
use crate::minecraft::libraries::{resolve_libraries, MavenCoordinate};
use crate::minecraft::version::Library;
use crate::minecraft::{LoaderKind, RuleContext, VersionMetadata};

#[derive(Debug, Deserialize)]
struct NeoForgeVersionsResp {
    versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModernInstallProfile {
    #[serde(default)]
    libraries: Vec<Library>,
    #[serde(default)]
    data: HashMap<String, SideValue>,
    #[serde(default)]
    processors: Vec<Processor>,
    /// Legacy pre-1.13 Forge install_profile.json fields:
    #[serde(default)]
    install: Option<LegacyForgeInstall>,
    #[serde(default)]
    version_info: Option<VersionMetadata>,
}

#[derive(Debug, Deserialize)]
struct SideValue {
    client: String,
}

#[derive(Debug, Deserialize)]
struct Processor {
    #[serde(default)]
    sides: Vec<String>,
    jar: String,
    #[serde(default)]
    classpath: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    outputs: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyForgeInstall {
    path: String,
    file_path: String,
}

/// Lists available Forge versions for a given Minecraft version (newest first).
pub async fn list_forge_versions(
    mc_version: &str,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<Vec<LoaderVersionSummary>> {
    let api_url = mirror.forge_versions_api(mc_version);
    let xml = downloader
        .get_text(&api_url)
        .await
        .map_err(|e| WmlError::Loader {
            loader: "forge".into(),
            message: format!("failed to fetch Forge Maven metadata: {e}"),
        })?;
    let re = Regex::new(r"<version>([^<]+)</version>").map_err(|e| WmlError::Loader {
        loader: "forge".into(),
        message: e.to_string(),
    })?;
    let prefix = format!("{mc_version}-");
    let mut versions: Vec<LoaderVersionSummary> = re
        .captures_iter(&xml)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .filter(|v| v.starts_with(&prefix))
        .map(|v| {
            let short = v.strip_prefix(&prefix).unwrap_or(v).to_string();
            LoaderVersionSummary {
                version: short,
                stable: true,
            }
        })
        .collect();
    versions.reverse();
    Ok(versions)
}

/// Lists available NeoForge versions for a given Minecraft version (newest first).
pub async fn list_neoforge_versions(
    mc_version: &str,
    downloader: &Downloader,
    mirror: &MirrorConfig,
) -> Result<Vec<LoaderVersionSummary>> {
    if mc_version == "1.20.1" {
        let resp: NeoForgeVersionsResp = downloader
            .get_json(mirror.neoforge_legacy_versions_api())
            .await
            .map_err(|e| WmlError::Loader {
                loader: "neoforge".into(),
                message: format!("failed to fetch NeoForge 1.20.1 versions: {e}"),
            })?;
        let prefix = "1.20.1-";
        let mut list: Vec<LoaderVersionSummary> = resp
            .versions
            .into_iter()
            .filter(|v| v.starts_with(prefix))
            .map(|v| {
                let short = v.strip_prefix(prefix).unwrap_or(&v).to_string();
                let stable = !short.contains("beta") && !short.contains("alpha");
                LoaderVersionSummary {
                    version: short,
                    stable,
                }
            })
            .collect();
        list.reverse();
        return Ok(list);
    }

    let expected_prefix = mc_to_neoforge_prefix(mc_version).ok_or_else(|| {
        WmlError::Config(if crate::i18n::is_zh() {
            format!("NeoForge 仅支持 Minecraft 1.20.1+ 或 26.1+（当前输入：'{mc_version}'）")
        } else {
            format!(
                "NeoForge is only available for Minecraft 1.20.1+ or 26.1+ (got '{mc_version}')"
            )
        })
    })?;

    let resp: NeoForgeVersionsResp = downloader
        .get_json(mirror.neoforge_versions_api())
        .await
        .map_err(|e| WmlError::Loader {
            loader: "neoforge".into(),
            message: format!("failed to fetch NeoForge versions: {e}"),
        })?;

    let mut list: Vec<LoaderVersionSummary> = resp
        .versions
        .into_iter()
        .filter(|v| v.starts_with(&expected_prefix))
        .map(|v| {
            let stable = !v.contains("beta") && !v.contains("alpha");
            LoaderVersionSummary { version: v, stable }
        })
        .collect();
    list.reverse();
    Ok(list)
}

/// Maps a Minecraft version string to its NeoForge Maven version prefix.
///
/// - Legacy 1.x format (`1.20.2`..=`1.21.x`): `1.<minor>[.<patch>]` -> `<minor>.<patch>.`
///   (e.g. `1.21.4` -> `21.4.`, `1.21` -> `21.0.`)
/// - CalVer 26.x+ format (`26.1`, `26.1.2`, `26.2`, ...): `<year>.<drop>[.<patch>]` -> `<year>.<drop>.<patch>.`
///   (e.g. `26.1` -> `26.1.0.`, `26.1.2` -> `26.1.2.`, `26.2` -> `26.2.0.`)
pub fn mc_to_neoforge_prefix(mc_version: &str) -> Option<String> {
    let base = mc_version.trim().split('-').next()?;
    let parts: Vec<&str> = base.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let major: u32 = parts[0].parse().ok()?;
    let minor: u32 = parts[1].parse().ok()?;
    let patch: u32 = parts.get(2).and_then(|p| p.parse().ok()).unwrap_or(0);

    if major == 1 {
        if minor < 20 || (minor == 20 && patch < 2) {
            return None;
        }
        return Some(format!("{minor}.{patch}."));
    }

    if major >= 26 {
        return Some(format!("{major}.{minor}.{patch}."));
    }

    None
}

/// Downloads and executes a Forge or NeoForge installer JAR, extracting embedded Maven artifacts,
/// running client-side processors via Java (for 1.13+ Forge and NeoForge), and returning the
/// loader's `VersionMetadata` to merge over vanilla.
#[allow(clippy::too_many_arguments)]
pub async fn install_forgelike(
    kind: LoaderKind,
    mc_version: &str,
    loader_version: Option<&str>,
    client_jar: &Path,
    required_java_major: u32,
    required_java_component: Option<&str>,
    java_preference: &JavaPreference,
    java_auto_download: bool,
    paths: &StoragePaths,
    downloader: &Downloader,
    mirror: &MirrorConfig,
    sink: &dyn EventSink,
) -> Result<(String, VersionMetadata)> {
    let chosen_ver = match loader_version {
        Some(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => {
            let spin = SpinnerGuard::start(
                sink,
                format!("Resolving latest {kind} version for Minecraft {mc_version}..."),
            );
            let versions_res = match kind {
                LoaderKind::Forge => list_forge_versions(mc_version, downloader, mirror).await,
                LoaderKind::NeoForge => {
                    list_neoforge_versions(mc_version, downloader, mirror).await
                }
                other => Err(WmlError::Loader {
                    loader: other.to_string(),
                    message: "not a Forge-like loader".into(),
                }),
            };
            spin.finish();
            let versions = versions_res?;
            versions
                .iter()
                .find(|v| v.stable)
                .or_else(|| versions.first())
                .map(|v| v.version.clone())
                .ok_or_else(|| WmlError::Loader {
                    loader: kind.to_string(),
                    message: format!("no {kind} versions found for Minecraft {mc_version}"),
                })?
        }
    };

    sink.detail(format!("Selected {kind} version {chosen_ver}"));

    let (installer_filename, installer_urls) =
        build_installer_urls(kind, mc_version, &chosen_ver, mirror);
    let installer_dir = paths.cache_dir.join("installers");
    fs::create_dir_all(&installer_dir).map_err(|e| WmlError::io_path(&installer_dir, e))?;
    let installer_path = installer_dir.join(&installer_filename);

    info!(loader = %kind, version = %chosen_ver, "downloading installer JAR");
    let dl_stats = downloader
        .download_file_with_progress(
            &DownloadTask {
                urls: installer_urls,
                dest: installer_path.clone(),
                checksum: None,
                label: installer_filename.clone(),
            },
            sink,
        )
        .await
        .map_err(|e| WmlError::Loader {
            loader: kind.to_string(),
            message: format!("failed to download {kind} {chosen_ver} installer: {e}"),
        })?;
    if dl_stats.downloaded {
        sink.ok(format!(
            "Downloaded {installer_filename} ({}, {})",
            format_bytes(dl_stats.bytes),
            format_speed(dl_stats.bytes, dl_stats.elapsed)
        ));
    } else {
        sink.ok(format!(
            "Using cached {installer_filename} ({})",
            format_bytes(dl_stats.bytes)
        ));
    }

    // Open installer JAR and read install_profile.json + optional version.json
    let extract_spin = SpinnerGuard::start(
        sink,
        "Unpacking installer metadata and bundled libraries...",
    );
    let meta_res = extract_installer_metadata(&installer_path, &paths.libraries_dir(), kind);
    extract_spin.finish();
    let (profile, maybe_version_json) = meta_res?;

    // Legacy pre-1.13 Forge format (`install` + `versionInfo` inside install_profile.json)
    if let (Some(legacy_install), Some(version_info)) = (profile.install, profile.version_info) {
        let coord = MavenCoordinate::parse(&legacy_install.path)?;
        let target = paths.libraries_dir().join(coord.relative_path());
        extract_single_zip_entry(&installer_path, &legacy_install.file_path, &target)?;
        info!(loader = %kind, version = %chosen_ver, "installed legacy Forge universal JAR");
        sink.ok(format!("Installed legacy {kind} universal JAR"));
        return Ok((chosen_ver, version_info));
    }

    let version_meta = maybe_version_json.ok_or_else(|| WmlError::Loader {
        loader: kind.to_string(),
        message: "installer JAR is missing version.json".into(),
    })?;

    // Download libraries needed by the installer processors
    if !profile.libraries.is_empty() {
        let dummy = VersionMetadata {
            id: format!("{kind}-installer"),
            libraries: profile.libraries.clone(),
            ..Default::default()
        };
        let rule_ctx = RuleContext::current();
        let resolved = resolve_libraries(&dummy, &paths.libraries_dir(), &rule_ctx, mirror)?;
        let tool_stats = downloader
            .download_many("Downloading loader tools", resolved.download_tasks, sink)
            .await?;
        sink.ok(tool_stats.format_summary("Installer tools"));
    }

    // Run client-side processors (required for 1.13+ Forge and all NeoForge)
    let client_processors: Vec<&Processor> = profile
        .processors
        .iter()
        .filter(|p| p.sides.is_empty() || p.sides.iter().any(|s| s == "client"))
        .collect();

    if !client_processors.is_empty() {
        let java = resolve_java_smart(&JavaResolveRequest {
            preference: java_preference,
            required_major: required_java_major,
            required_component: required_java_component,
            auto_download: java_auto_download,
            paths,
            downloader: Some(downloader),
            sink,
        })
        .await?;
        let temp_data_dir = paths
            .cache_dir
            .join("installer-data")
            .join(format!("{kind}-{chosen_ver}"));
        fs::create_dir_all(&temp_data_dir).map_err(|e| WmlError::io_path(&temp_data_dir, e))?;

        let data_map = build_processor_data_map(
            &profile.data,
            &installer_path,
            &temp_data_dir,
            &paths.libraries_dir(),
            client_jar,
            &paths.data_dir,
        )?;

        let total_procs = client_processors.len();
        info!(
            count = total_procs,
            java = %java.path.display(),
            "running loader installation processors"
        );

        let mut executed = 0usize;
        let mut skipped = 0usize;
        for (idx, proc) in client_processors.iter().enumerate() {
            let short_jar = proc
                .jar
                .split(':')
                .nth(1)
                .unwrap_or(proc.jar.as_str());
            if processor_outputs_valid(proc, &data_map)? {
                debug!(index = idx, jar = %proc.jar, "skipping already-completed processor");
                skipped += 1;
                continue;
            }
            let spin = SpinnerGuard::start(
                sink,
                format!("Running processor [{}/{total_procs}]: {short_jar}...", idx + 1),
            );
            let res = run_processor(proc, &data_map, &paths.libraries_dir(), &java.path, kind).await;
            spin.finish();
            res?;
            executed += 1;
        }
        sink.ok(format!(
            "Processors complete: {executed} ran, {skipped} cached (Java {})",
            java.raw_version
        ));
    }

    Ok((chosen_ver, version_meta))
}

fn build_installer_urls(
    kind: LoaderKind,
    mc_version: &str,
    loader_version: &str,
    mirror: &MirrorConfig,
) -> (String, Vec<String>) {
    match kind {
        LoaderKind::Forge => {
            let full_ver = if loader_version.starts_with(&format!("{mc_version}-")) {
                loader_version.to_string()
            } else {
                format!("{mc_version}-{loader_version}")
            };
            let filename = format!("forge-{full_ver}-installer.jar");
            let official = format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{full_ver}/{filename}"
            );
            let mirrored = mirror.rewrite_maven_url(&official);
            let mut urls = vec![mirrored.clone()];
            if mirrored != official {
                urls.push(official);
            }
            (filename, urls)
        }
        LoaderKind::NeoForge => {
            let (official, filename) = if mc_version == "1.20.1" {
                let full_ver = if loader_version.starts_with("1.20.1-") {
                    loader_version.to_string()
                } else {
                    format!("1.20.1-{loader_version}")
                };
                let fname = format!("forge-{full_ver}-installer.jar");
                let url = format!(
                    "https://maven.neoforged.net/releases/net/neoforged/forge/{full_ver}/{fname}"
                );
                (url, fname)
            } else {
                let fname = format!("neoforge-{loader_version}-installer.jar");
                let url = format!(
                    "https://maven.neoforged.net/releases/net/neoforged/neoforge/{loader_version}/{fname}"
                );
                (url, fname)
            };
            let mirrored = mirror.rewrite_maven_url(&official);
            let mut urls = vec![mirrored.clone()];
            if mirrored != official {
                urls.push(official);
            }
            (filename, urls)
        }
        _ => (String::new(), Vec::new()),
    }
}

fn extract_installer_metadata(
    installer_path: &Path,
    libraries_dir: &Path,
    kind: LoaderKind,
) -> Result<(ModernInstallProfile, Option<VersionMetadata>)> {
    let file = File::open(installer_path).map_err(|e| WmlError::io_path(installer_path, e))?;
    let mut archive = ZipArchive::new(file).map_err(|e| WmlError::Archive {
        context: installer_path.display().to_string(),
        message: e.to_string(),
    })?;

    // Extract any bundled `maven/` files inside the installer jar directly into libraries_dir.
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| WmlError::Archive {
            context: installer_path.display().to_string(),
            message: e.to_string(),
        })?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if let Some(rel) = name.strip_prefix("maven/") {
            let dest = safe_join_relative(libraries_dir, rel)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
            }
            let mut out = File::create(&dest).map_err(|e| WmlError::io_path(&dest, e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| WmlError::io_path(&dest, e))?;
        }
    }

    let profile_text = read_zip_text(&mut archive, "install_profile.json").ok_or_else(|| {
        WmlError::Loader {
            loader: kind.to_string(),
            message: "installer JAR is missing install_profile.json".into(),
        }
    })?;
    let profile: ModernInstallProfile = serde_json::from_str(&profile_text)
        .map_err(|e| WmlError::json("parsing install_profile.json", e))?;

    let version_meta = if let Some(ver_text) = read_zip_text(&mut archive, "version.json") {
        Some(
            serde_json::from_str::<VersionMetadata>(&ver_text)
                .map_err(|e| WmlError::json("parsing installer version.json", e))?,
        )
    } else {
        None
    };

    Ok((profile, version_meta))
}

fn read_zip_text(archive: &mut ZipArchive<File>, entry_name: &str) -> Option<String> {
    let mut entry = archive.by_name(entry_name).ok()?;
    let mut text = String::new();
    entry.read_to_string(&mut text).ok()?;
    Some(text)
}

fn extract_single_zip_entry(zip_path: &Path, entry_name: &str, dest: &Path) -> Result<()> {
    let file = File::open(zip_path).map_err(|e| WmlError::io_path(zip_path, e))?;
    let mut archive = ZipArchive::new(file).map_err(|e| WmlError::Archive {
        context: zip_path.display().to_string(),
        message: e.to_string(),
    })?;
    let trimmed = entry_name.trim_start_matches('/');
    let mut entry = archive.by_name(trimmed).map_err(|e| WmlError::Archive {
        context: format!("{} -> {}", zip_path.display(), trimmed),
        message: e.to_string(),
    })?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
    }
    let mut out = File::create(dest).map_err(|e| WmlError::io_path(dest, e))?;
    std::io::copy(&mut entry, &mut out).map_err(|e| WmlError::io_path(dest, e))?;
    Ok(())
}

fn build_processor_data_map(
    raw_data: &HashMap<String, SideValue>,
    installer_path: &Path,
    temp_data_dir: &Path,
    libraries_dir: &Path,
    client_jar: &Path,
    root_dir: &Path,
) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    map.insert("SIDE".to_string(), "client".to_string());
    map.insert(
        "MINECRAFT_JAR".to_string(),
        client_jar.display().to_string(),
    );
    map.insert(
        "INSTALLER".to_string(),
        installer_path.display().to_string(),
    );
    map.insert("ROOT".to_string(), root_dir.display().to_string());
    map.insert(
        "LIBRARY_DIR".to_string(),
        libraries_dir.display().to_string(),
    );

    for (key, sv) in raw_data {
        let val = sv.client.trim();
        let resolved = if val.starts_with('[') && val.ends_with(']') {
            let coord = MavenCoordinate::parse(&val[1..val.len() - 1])?;
            libraries_dir.join(coord.relative_path()).display().to_string()
        } else if val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2 {
            val[1..val.len() - 1].to_string()
        } else if val.starts_with('/') {
            let dest = safe_join_relative(temp_data_dir, val.trim_start_matches('/'))?;
            extract_single_zip_entry(installer_path, val, &dest)?;
            dest.display().to_string()
        } else {
            val.to_string()
        };
        map.insert(key.clone(), resolved);
    }

    Ok(map)
}

fn resolve_processor_token(
    token: &str,
    data_map: &HashMap<String, String>,
    libraries_dir: &Path,
) -> Result<String> {
    if token.starts_with('[') && token.ends_with(']') && token.len() > 2 {
        let coord = MavenCoordinate::parse(&token[1..token.len() - 1])?;
        return Ok(libraries_dir
            .join(coord.relative_path())
            .display()
            .to_string());
    }
    if token.starts_with('{') && token.ends_with('}') && token.len() > 2 {
        let key = &token[1..token.len() - 1];
        if let Some(val) = data_map.get(key) {
            return Ok(val.clone());
        }
    }
    let mut out = token.to_string();
    for (k, v) in data_map {
        let needle = format!("{{{k}}}");
        if out.contains(&needle) {
            out = out.replace(&needle, v);
        }
    }
    Ok(out)
}

fn processor_outputs_valid(proc: &Processor, data_map: &HashMap<String, String>) -> Result<bool> {
    if proc.outputs.is_empty() {
        return Ok(false);
    }
    for (raw_path, raw_sha1) in &proc.outputs {
        let resolved_path = resolve_processor_token(raw_path, data_map, Path::new(""))?;
        let expected_sha1 = resolve_processor_token(raw_sha1, data_map, Path::new(""))?
            .trim_matches('\'')
            .to_ascii_lowercase();
        let path = Path::new(&resolved_path);
        if !path.is_file() {
            return Ok(false);
        }
        let actual = sha1_hex_sync(path)?;
        if actual != expected_sha1 {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn run_processor(
    proc: &Processor,
    data_map: &HashMap<String, String>,
    libraries_dir: &Path,
    java_bin: &Path,
    kind: LoaderKind,
) -> Result<()> {
    let jar_coord = MavenCoordinate::parse(&proc.jar)?;
    let jar_path = libraries_dir.join(jar_coord.relative_path());
    let main_class = read_jar_main_class(&jar_path).ok_or_else(|| WmlError::Loader {
        loader: kind.to_string(),
        message: format!(
            "processor JAR '{}' is missing Main-Class in MANIFEST.MF",
            jar_path.display()
        ),
    })?;

    let mut cp_entries: Vec<PathBuf> = vec![jar_path.clone()];
    for cp_coord_str in &proc.classpath {
        let c = MavenCoordinate::parse(cp_coord_str)?;
        cp_entries.push(libraries_dir.join(c.relative_path()));
    }
    let classpath = std::env::join_paths(&cp_entries)
        .map_err(|e| WmlError::Loader {
            loader: kind.to_string(),
            message: format!("failed to join processor classpath: {e}"),
        })?
        .to_string_lossy()
        .into_owned();

    let mut args = Vec::with_capacity(proc.args.len());
    for raw in &proc.args {
        args.push(resolve_processor_token(raw, data_map, libraries_dir)?);
    }

    debug!(jar = %proc.jar, %main_class, "executing processor");
    let output = Command::new(java_bin)
        .arg("-cp")
        .arg(&classpath)
        .arg(&main_class)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| WmlError::Loader {
            loader: kind.to_string(),
            message: format!("failed to spawn Java processor '{}': {e}", proc.jar),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(WmlError::Loader {
            loader: kind.to_string(),
            message: format!(
                "processor '{}' failed (exit {}): {} {}",
                proc.jar,
                output.status.code().unwrap_or(-1),
                stderr.trim(),
                stdout.trim()
            ),
        });
    }

    Ok(())
}

fn read_jar_main_class(jar_path: &Path) -> Option<String> {
    let file = File::open(jar_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let manifest = read_zip_text(&mut archive, "META-INF/MANIFEST.MF")?;
    for line in manifest.lines() {
        if let Some(rest) = line.strip_prefix("Main-Class:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn safe_join_relative(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut out = root.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::CurDir => {}
            _ => {
                return Err(WmlError::UnsafeArchivePath {
                    entry: rel.to_string(),
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_mc_version_to_neoforge_prefix() {
        assert_eq!(mc_to_neoforge_prefix("1.21.4").as_deref(), Some("21.4."));
        assert_eq!(mc_to_neoforge_prefix("1.21").as_deref(), Some("21.0."));
        assert_eq!(mc_to_neoforge_prefix("1.20.4").as_deref(), Some("20.4."));
        assert_eq!(mc_to_neoforge_prefix("1.19.4"), None);
        assert_eq!(mc_to_neoforge_prefix("26.1").as_deref(), Some("26.1.0."));
        assert_eq!(mc_to_neoforge_prefix("26.1.2").as_deref(), Some("26.1.2."));
        assert_eq!(mc_to_neoforge_prefix("26.2").as_deref(), Some("26.2.0."));
    }
}
