use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::config::{atomic_write_str, StoragePaths};
use crate::download::{Checksum, DownloadTask, Downloader};
use crate::error::{Result, WmlError};
use crate::events::{EventSink, EventSinkExt, SpinnerGuard};
use crate::launch::java::{probe_java, JavaRuntime};

/// Official Mojang Java Runtime manifest endpoint (strictly official, zero third-party mirrors).
pub const MOJANG_JAVA_RUNTIMES_URL: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

const RUNTIME_MARKER_FILE: &str = ".wml-runtime.json";

/// Top-level Mojang `all.json` schema: `<platform_key> -> <component_name> -> Vec<RuntimeEntry>`.
pub type JavaRuntimeProducts = HashMap<String, HashMap<String, Vec<JavaRuntimeRelease>>>;

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeRelease {
    pub manifest: JavaRuntimeManifestRef,
    pub version: JavaRuntimeVersionInfo,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeManifestRef {
    pub sha1: String,
    #[serde(default)]
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeVersionInfo {
    pub name: String,
    #[serde(default)]
    pub released: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeFilesManifest {
    pub files: HashMap<String, JavaRuntimeFileEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum JavaRuntimeFileEntry {
    Directory,
    File {
        #[serde(default)]
        executable: bool,
        downloads: JavaRuntimeFileDownloads,
    },
    Link {
        target: String,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeFileDownloads {
    pub raw: JavaRuntimeDownloadBlob,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeDownloadBlob {
    pub sha1: String,
    #[serde(default)]
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedRuntimeRecord {
    pub component: String,
    pub version_name: String,
    pub major_version: u32,
    pub platform: String,
    pub java_executable: PathBuf,
    pub installed_at: DateTime<Utc>,
}

/// Maps a user-provided Java specifier (`8`, `17`, `21`, or an explicit Mojang component name)
/// to its canonical Mojang Java Runtime component name.
pub fn resolve_component_for_spec(spec: &str) -> Result<String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(WmlError::Config(
            "Java runtime specifier cannot be empty (e.g. 8, 17, 21, or java-runtime-delta)".into(),
        ));
    }
    if let Ok(major) = trimmed.parse::<u32>() {
        return Ok(component_for_major(major).to_string());
    }
    // Validate safe directory component name (no path separators or traversal)
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(WmlError::Config(format!(
            "Invalid Java runtime component name '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Canonical Mojang runtime component name for a given Java major version.
pub fn component_for_major(major: u32) -> &'static str {
    match major {
        0..=8 => "jre-legacy",
        9..=16 => "java-runtime-alpha",
        17..=20 => "java-runtime-gamma",
        21..=24 => "java-runtime-delta",
        _ => "java-runtime-epsilon",
    }
}

/// Returns candidate Mojang platform keys for a given `(os, arch)` pair in preference order.
pub fn mojang_platform_keys_for(os: &str, arch: &str) -> &'static [&'static str] {
    match (os, arch) {
        ("windows", "x86_64") => &["windows-x64"],
        ("windows", "aarch64") => &["windows-arm64", "windows-x64"],
        ("windows", "x86") => &["windows-x86"],
        ("macos", "aarch64") => &["mac-os-arm64", "mac-os"],
        ("macos", "x86_64") => &["mac-os"],
        ("linux", "x86_64") => &["linux"],
        ("linux", "x86") => &["linux-i386"],
        ("linux", "aarch64") => &["linux-arm64"],
        _ => &["linux"],
    }
}

pub fn current_mojang_platform_keys() -> &'static [&'static str] {
    mojang_platform_keys_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Selects the best matching `(platform_key, release)` from the parsed Mojang `all.json` products map.
pub fn select_release_for_platform<'a>(
    products: &'a JavaRuntimeProducts,
    component: &str,
    platform_keys: &[&str],
) -> Option<(String, &'a JavaRuntimeRelease)> {
    for &plat in platform_keys {
        if let Some(comp_map) = products.get(plat) {
            if let Some(releases) = comp_map.get(component) {
                if let Some(first) = releases.first() {
                    return Some((plat.to_string(), first));
                }
            }
        }
    }
    None
}

/// Locates the `java` / `java.exe` binary inside a managed runtime directory.
pub fn find_java_binary_in_runtime_dir(runtime_dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let candidates = [
        runtime_dir.join("bin").join(exe),
        runtime_dir
            .join("jre.bundle")
            .join("Contents")
            .join("Home")
            .join("bin")
            .join(exe),
        runtime_dir
            .join("Contents")
            .join("Home")
            .join("bin")
            .join(exe),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Lists all WML-managed official Java runtimes installed under `data_dir/runtimes/`.
pub fn list_managed_runtimes(paths: &StoragePaths) -> Vec<ManagedRuntimeRecord> {
    let root = paths.runtimes_dir();
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let component = entry.file_name().to_string_lossy().into_owned();
        let marker = dir.join(RUNTIME_MARKER_FILE);
        if marker.is_file() {
            if let Ok(raw) = fs::read_to_string(&marker) {
                if let Ok(rec) = serde_json::from_str::<ManagedRuntimeRecord>(&raw) {
                    if rec.java_executable.is_file() {
                        out.push(rec);
                        continue;
                    }
                }
            }
        }
        // Fallback probe if directory exists without marker
        if let Some(bin) = find_java_binary_in_runtime_dir(&dir) {
            if let Ok(probed) = probe_java(&bin) {
                out.push(ManagedRuntimeRecord {
                    component,
                    version_name: probed.raw_version,
                    major_version: probed.major_version,
                    platform: current_mojang_platform_keys()
                        .first()
                        .copied()
                        .unwrap_or("unknown")
                        .to_string(),
                    java_executable: bin,
                    installed_at: Utc::now(),
                });
            }
        }
    }

    out.sort_by(|a, b| a.major_version.cmp(&b.major_version).then(a.component.cmp(&b.component)));
    out
}

/// Downloads and installs a Mojang official Java Runtime into `data_dir/runtimes/<component>/`.
pub async fn install_official_java_runtime(
    spec: &str,
    paths: &StoragePaths,
    downloader: &Downloader,
    sink: &dyn EventSink,
) -> Result<(ManagedRuntimeRecord, JavaRuntime)> {
    let component = resolve_component_for_spec(spec)?;
    let zh = crate::i18n::is_zh();

    sink.next_step(if zh {
        format!("获取 Mojang 官方 Java 运行时清单 ({component})")
    } else {
        format!("Fetching official Mojang Java runtime manifest ({component})")
    });
    let spin = SpinnerGuard::start(
        sink,
        if zh {
            "正在获取官方 Java 运行时清单...".to_string()
        } else {
            "Fetching official Java runtime catalog...".to_string()
        },
    );
    let products_res: Result<JavaRuntimeProducts> =
        downloader.get_json(MOJANG_JAVA_RUNTIMES_URL).await;
    spin.finish();
    let products = products_res?;

    let platform_keys = current_mojang_platform_keys();
    let (platform, release) =
        select_release_for_platform(&products, &component, platform_keys).ok_or_else(|| {
            WmlError::Config(if zh {
                format!(
                    "Mojang 官方清单中未找到适用于当前平台 ({}/{}) 的 Java 组件 '{}'。请安装对应版本的系统 JDK 并通过 `instance.toml` 或 `--java` 指定。",
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    component
                )
            } else {
                format!(
                    "Official Mojang runtime catalog has no '{component}' package for {}/{}. Install a local JDK and configure it via `instance.toml` or `--java`.",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                )
            })
        })?;

    sink.ok(if zh {
        format!(
            "已解析官方运行时 {} ({}, 平台: {})",
            component, release.version.name, platform
        )
    } else {
        format!(
            "Resolved official runtime {} ({}, platform: {})",
            component, release.version.name, platform
        )
    });

    // Fetch file manifest (and verify its SHA1 via cache download)
    let manifest_cache = paths
        .cache_dir
        .join("java-manifests")
        .join(format!("{platform}-{component}-{}.json", release.manifest.sha1));
    let m_spin = SpinnerGuard::start(
        sink,
        if zh {
            format!("正在下载 {component} 文件清单...")
        } else {
            format!("Fetching file manifest for {component}...")
        },
    );
    let m_dl_res = downloader
        .download_file(&DownloadTask {
            urls: vec![release.manifest.url.clone()],
            dest: manifest_cache.clone(),
            checksum: Some(Checksum::Sha1(release.manifest.sha1.clone())),
            label: format!("java-manifest:{component}"),
        })
        .await;
    m_spin.finish();
    m_dl_res?;

    let manifest_text =
        fs::read_to_string(&manifest_cache).map_err(|e| WmlError::io_path(&manifest_cache, e))?;
    let files_manifest: JavaRuntimeFilesManifest =
        serde_json::from_str(&manifest_text).map_err(|e| {
            WmlError::json(
                format!("parsing Mojang Java file manifest for '{component}'"),
                e,
            )
        })?;

    let runtime_dir = paths.runtimes_dir().join(&component);
    fs::create_dir_all(&runtime_dir).map_err(|e| WmlError::io_path(&runtime_dir, e))?;

    let mut download_tasks = Vec::new();
    let mut executable_paths = Vec::new();
    let mut links: Vec<(PathBuf, String)> = Vec::new();

    for (rel_path, entry) in &files_manifest.files {
        let dest = safe_runtime_path(&runtime_dir, rel_path)?;
        match entry {
            JavaRuntimeFileEntry::Directory => {
                fs::create_dir_all(&dest).map_err(|e| WmlError::io_path(&dest, e))?;
            }
            JavaRuntimeFileEntry::File {
                executable,
                downloads,
            } => {
                download_tasks.push(DownloadTask {
                    urls: vec![downloads.raw.url.clone()],
                    dest: dest.clone(),
                    checksum: Some(Checksum::Sha1(downloads.raw.sha1.clone())),
                    label: rel_path.clone(),
                });
                if *executable {
                    executable_paths.push(dest);
                }
            }
            JavaRuntimeFileEntry::Link { target } => {
                links.push((dest, target.clone()));
            }
        }
    }

    sink.next_step(if zh {
        format!(
            "下载并校验官方 Java 运行时 ({} 个文件)",
            download_tasks.len()
        )
    } else {
        format!(
            "Downloading & verifying official Java runtime ({} files)",
            download_tasks.len()
        )
    });
    let stats = downloader
        .download_many(
            crate::i18n::tr("Downloading Java runtime", "下载 Java 运行时"),
            download_tasks,
            sink,
        )
        .await?;
    sink.ok(stats.format_summary(crate::i18n::tr("Java runtime", "Java 运行时")));

    // Apply executable permissions on Unix and create symlinks.
    sink.next_step(crate::i18n::tr(
        "Finalizing Java runtime permissions & links",
        "配置 Java 运行时权限与符号链接",
    ));
    apply_executable_bits(&executable_paths)?;
    apply_runtime_links(&links)?;

    let java_bin = find_java_binary_in_runtime_dir(&runtime_dir).ok_or_else(|| {
        WmlError::InvalidJava {
            path: runtime_dir.clone(),
            reason: "downloaded Mojang Java runtime is missing `bin/java` executable".into(),
        }
    })?;
    let probed = probe_java(&java_bin)?;

    let record = ManagedRuntimeRecord {
        component: component.clone(),
        version_name: release.version.name.clone(),
        major_version: probed.major_version,
        platform,
        java_executable: java_bin,
        installed_at: Utc::now(),
    };
    let record_json = serde_json::to_string_pretty(&record)
        .map_err(|e| WmlError::json("serializing managed Java runtime record", e))?;
    atomic_write_str(&runtime_dir.join(RUNTIME_MARKER_FILE), &record_json)?;

    info!(
        component = %record.component,
        version = %probed.raw_version,
        path = %probed.path.display(),
        "installed official Mojang Java runtime"
    );
    sink.ok(if zh {
        format!(
            "官方 Java 运行时 '{}' (Java {}) 已就绪: {}",
            record.component,
            probed.raw_version,
            probed.path.display()
        )
    } else {
        format!(
            "Official Java runtime '{}' (Java {}) ready at {}",
            record.component,
            probed.raw_version,
            probed.path.display()
        )
    });

    Ok((record, probed))
}

/// Removes a WML-managed official Java runtime by component name or major version (`8`/`17`/`21`).
pub fn remove_managed_runtime(paths: &StoragePaths, spec: &str) -> Result<(String, PathBuf)> {
    let component = resolve_component_for_spec(spec)?;
    let target_dir = paths.runtimes_dir().join(&component);
    if !target_dir.exists() {
        return Err(WmlError::Config(if crate::i18n::is_zh() {
            format!("未找到已托管的官方 Java 运行时 '{component}'。")
        } else {
            format!("Managed Java runtime '{component}' is not installed.")
        }));
    }
    fs::remove_dir_all(&target_dir).map_err(|e| WmlError::io_path(&target_dir, e))?;
    Ok((component, target_dir))
}

fn safe_runtime_path(root: &Path, rel: &str) -> Result<PathBuf> {
    let normalized = rel.replace('\\', "/");
    let mut out = root.to_path_buf();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(WmlError::UnsafeArchivePath {
                    entry: rel.to_string(),
                });
            }
        }
    }
    Ok(out)
}

#[cfg(unix)]
fn apply_executable_bits(paths: &[PathBuf]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for p in paths {
        if p.is_file() {
            let mut perms = fs::metadata(p)
                .map_err(|e| WmlError::io_path(p, e))?
                .permissions();
            let mode = perms.mode() | 0o755;
            perms.set_mode(mode);
            fs::set_permissions(p, perms).map_err(|e| WmlError::io_path(p, e))?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_executable_bits(_paths: &[PathBuf]) -> Result<()> {
    Ok(())
}

fn apply_runtime_links(links: &[(PathBuf, String)]) -> Result<()> {
    for (link_path, target) in links {
        if let Some(parent) = link_path.parent() {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        if link_path.exists() || link_path.symlink_metadata().is_ok() {
            let _ = fs::remove_file(link_path);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link_path)
                .map_err(|e| WmlError::io_path(link_path, e))?;
        }
        #[cfg(windows)]
        {
            // On Windows, unprivileged symlink creation may be disallowed; resolve target if possible or warn cleanly.
            let target_path = Path::new(target);
            let res = if target_path.is_dir() {
                std::os::windows::fs::symlink_dir(target_path, link_path)
            } else {
                std::os::windows::fs::symlink_file(target_path, link_path)
            };
            if let Err(err) = res {
                debug!(
                    link = %link_path.display(),
                    target,
                    error = %err,
                    "skipping optional symlink on Windows"
                );
                // Fallback: if relative target exists as a regular file, copy it so the runtime stays functional.
                if let Some(parent) = link_path.parent() {
                    let resolved = parent.join(target);
                    if resolved.is_file() {
                        if let Err(copy_err) = fs::copy(&resolved, link_path) {
                            warn!(error = %copy_err, "fallback copy for runtime link failed");
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_java_majors_and_platforms_accurately() {
        assert_eq!(resolve_component_for_spec("8").unwrap(), "jre-legacy");
        assert_eq!(
            resolve_component_for_spec("17").unwrap(),
            "java-runtime-gamma"
        );
        assert_eq!(
            resolve_component_for_spec("21").unwrap(),
            "java-runtime-delta"
        );
        assert_eq!(
            resolve_component_for_spec("java-runtime-delta").unwrap(),
            "java-runtime-delta"
        );
        assert!(resolve_component_for_spec("../escape").is_err());

        assert_eq!(mojang_platform_keys_for("windows", "x86_64"), &["windows-x64"]);
        assert_eq!(
            mojang_platform_keys_for("windows", "aarch64"),
            &["windows-arm64", "windows-x64"]
        );
        assert_eq!(
            mojang_platform_keys_for("macos", "aarch64"),
            &["mac-os-arm64", "mac-os"]
        );
        assert_eq!(mojang_platform_keys_for("linux", "x86_64"), &["linux"]);
        assert_eq!(mojang_platform_keys_for("linux", "aarch64"), &["linux-arm64"]);
    }

    #[test]
    fn parses_mojang_all_json_and_file_manifest() {
        let all_json = r#"{
            "windows-x64": {
                "java-runtime-delta": [
                    {
                        "manifest": {
                            "sha1": "abc123",
                            "size": 12345,
                            "url": "https://piston-meta.mojang.com/v1/packages/abc/manifest.json"
                        },
                        "version": {
                            "name": "21.0.3",
                            "released": "2024-04-16T00:00:00+00:00"
                        }
                    }
                ]
            },
            "mac-os": {
                "jre-legacy": [
                    {
                        "manifest": {
                            "sha1": "def456",
                            "size": 999,
                            "url": "https://piston-meta.mojang.com/v1/packages/def/manifest.json"
                        },
                        "version": {
                            "name": "8u74",
                            "released": "2016-01-01T00:00:00+00:00"
                        }
                    }
                ]
            }
        }"#;

        let products: JavaRuntimeProducts = serde_json::from_str(all_json).expect("parse all.json");
        let (plat, rel) = select_release_for_platform(
            &products,
            "java-runtime-delta",
            mojang_platform_keys_for("windows", "x86_64"),
        )
        .expect("win x64 delta");
        assert_eq!(plat, "windows-x64");
        assert_eq!(rel.version.name, "21.0.3");

        // macOS arm64 falls back to mac-os for jre-legacy when mac-os-arm64 is absent
        let (mac_plat, mac_rel) = select_release_for_platform(
            &products,
            "jre-legacy",
            mojang_platform_keys_for("macos", "aarch64"),
        )
        .expect("mac arm64 legacy fallback");
        assert_eq!(mac_plat, "mac-os");
        assert_eq!(mac_rel.version.name, "8u74");

        let files_json = r#"{
            "files": {
                "bin": { "type": "directory" },
                "bin/java": {
                    "type": "file",
                    "executable": true,
                    "downloads": {
                        "raw": {
                            "sha1": "0123456789abcdef",
                            "size": 100,
                            "url": "https://piston-data.mojang.com/v1/objects/0123/java"
                        }
                    }
                },
                "lib/libjli.so": {
                    "type": "link",
                    "target": "jli/libjli.so"
                }
            }
        }"#;
        let files: JavaRuntimeFilesManifest =
            serde_json::from_str(files_json).expect("parse files manifest");
        assert_eq!(files.files.len(), 3);
        assert!(matches!(
            files.files.get("bin/java"),
            Some(JavaRuntimeFileEntry::File {
                executable: true,
                ..
            })
        ));
        assert!(matches!(
            files.files.get("lib/libjli.so"),
            Some(JavaRuntimeFileEntry::Link { target }) if target == "jli/libjli.so"
        ));
    }
}
