use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::config::{JavaPreference, StoragePaths};
use crate::download::Downloader;
use crate::error::{Result, WmlError};
use crate::events::{EventSink, EventSinkExt};
use crate::launch::java_runtime::{
    component_for_major, install_official_java_runtime, list_managed_runtimes,
};

#[derive(Debug, Clone)]
pub struct JavaRuntime {
    pub path: PathBuf,
    pub major_version: u32,
    pub raw_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JavaSource {
    Managed,
    System,
}

impl std::fmt::Display for JavaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Managed => write!(f, "managed"),
            Self::System => write!(f, "system"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredJava {
    pub source: JavaSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    pub major_version: u32,
    pub raw_version: String,
    pub path: PathBuf,
}

/// Result of checking locally installed & WML-managed Java runtimes before any network download.
#[derive(Debug, Clone)]
pub enum LocalJavaLookup {
    /// Exact match found (either explicit path, exact managed runtime, or exact local major).
    Exact(JavaRuntime),
    /// No exact major match found, but a local Java fallback exists.
    CompatibleFallback {
        runtime: JavaRuntime,
        target_major: u32,
        suggested_component: String,
    },
    /// No suitable Java runtime was found locally or in WML managed runtimes.
    Missing {
        target_major: u32,
        suggested_component: String,
    },
}

/// Checks WML-managed runtimes and local/system Java installations WITHOUT performing any downloads.
pub fn lookup_local_or_managed_java(
    preference: &JavaPreference,
    required_major: u32,
    required_component: Option<&str>,
    paths: &StoragePaths,
) -> Result<LocalJavaLookup> {
    match preference {
        JavaPreference::Path(path) => {
            let rt = probe_java(path)?;
            if rt.major_version < required_major {
                warn!(
                    found = rt.major_version,
                    required = required_major,
                    path = %rt.path.display(),
                    "specified Java version is older than required"
                );
            }
            Ok(LocalJavaLookup::Exact(rt))
        }
        JavaPreference::Major(target_major) => {
            let target_component = component_for_major(*target_major).to_string();
            if let Some(rt) = find_managed_match(paths, Some(&target_component), *target_major) {
                return Ok(LocalJavaLookup::Exact(rt));
            }
            let system = probe_system_javas();
            if let Some(exact) = select_exact_major(&system, *target_major) {
                return Ok(LocalJavaLookup::Exact(exact));
            }
            Ok(LocalJavaLookup::Missing {
                target_major: *target_major,
                suggested_component: target_component,
            })
        }
        JavaPreference::Auto => {
            let suggested_component = required_component
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| component_for_major(required_major))
                .to_string();

            if let Some(rt) = find_managed_match(paths, required_component, required_major) {
                return Ok(LocalJavaLookup::Exact(rt));
            }
            let system = probe_system_javas();
            if let Some(exact) = select_exact_major(&system, required_major) {
                return Ok(LocalJavaLookup::Exact(exact));
            }
            if let Some(compat) = select_compatible_or_fallback(&system, required_major) {
                return Ok(LocalJavaLookup::CompatibleFallback {
                    runtime: compat,
                    target_major: required_major,
                    suggested_component,
                });
            }
            Ok(LocalJavaLookup::Missing {
                target_major: required_major,
                suggested_component,
            })
        }
    }
}

/// Request passed into [`resolve_java_smart`].
pub struct JavaResolveRequest<'a> {
    pub preference: &'a JavaPreference,
    pub required_major: u32,
    pub required_component: Option<&'a str>,
    pub auto_download: bool,
    pub paths: &'a StoragePaths,
    pub downloader: Option<&'a Downloader>,
    pub sink: &'a dyn EventSink,
}

/// Resolves a Java runtime following the full Stage 3 smart priority chain:
/// 1. Explicit path (`JavaPreference::Path`) -> probe directly
/// 2. Explicit major (`JavaPreference::Major(m)`) -> managed official runtime matching `m`
///    -> system Java matching `m` -> auto-download official Mojang runtime for `m` (if enabled)
/// 3. Auto (`JavaPreference::Auto`) -> match `version.json` requirement:
///    managed official runtime (exact component or major) -> system Java (exact major)
///    -> auto-download official Mojang runtime (if enabled & downloader provided)
///    -> compatible local Java (`>= required_major`) -> highest available local Java with warning.
pub async fn resolve_java_smart(req: &JavaResolveRequest<'_>) -> Result<JavaRuntime> {
    match req.preference {
        JavaPreference::Path(path) => {
            let rt = probe_java(path)?;
            if rt.major_version < req.required_major {
                warn!(
                    found = rt.major_version,
                    required = req.required_major,
                    path = %rt.path.display(),
                    "specified Java version is older than required"
                );
            }
            Ok(rt)
        }
        JavaPreference::Major(target_major) => {
            let target_component = component_for_major(*target_major);
            if let Some(rt) = find_managed_match(req.paths, Some(target_component), *target_major) {
                return Ok(rt);
            }
            let system = probe_system_javas();
            if let Some(exact) = select_exact_major(&system, *target_major) {
                return Ok(exact);
            }
            if req.auto_download {
                if let Some(dl) = req.downloader {
                    let (_, rt) =
                        install_official_java_runtime(target_component, req.paths, dl, req.sink)
                            .await?;
                    return Ok(rt);
                }
            }
            Err(WmlError::InvalidJava {
                path: PathBuf::from(format!("java-{target_major}")),
                reason: if crate::i18n::is_zh() {
                    format!("未找到 Java {target_major} 运行时；请运行 `wml java install {target_major}` 安装官方运行时或开启 java.auto_download。")
                } else {
                    format!("Java {target_major} runtime not found; run `wml java install {target_major}` or enable java.auto_download.")
                },
            })
        }
        JavaPreference::Auto => {
            // 1. Prefer WML-managed official Java matching required component or major version
            if let Some(rt) =
                find_managed_match(req.paths, req.required_component, req.required_major)
            {
                return Ok(rt);
            }

            // 2. Scan system Javas (JAVA_HOME, PATH default Java, OS JDK directories) for exact major match
            let system = probe_system_javas();
            if let Some(exact) = select_exact_major(&system, req.required_major) {
                return Ok(exact);
            }

            // 3. Auto-download official Mojang Java runtime when enabled
            if req.auto_download {
                if let Some(dl) = req.downloader {
                    let spec = req
                        .required_component
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| component_for_major(req.required_major));
                    match install_official_java_runtime(spec, req.paths, dl, req.sink).await {
                        Ok((_, rt)) => return Ok(rt),
                        Err(err) => {
                            // If offline or platform lacks a Mojang bundle (e.g. Linux ARM64),
                            // gracefully fall back to any compatible local Java if present.
                            if let Some(compat) = select_compatible_or_fallback(&system, req.required_major) {
                                warn!(
                                    error = %err,
                                    fallback = %compat.path.display(),
                                    "official Java auto-download failed; falling back to local Java"
                                );
                                req.sink.warn(if crate::i18n::is_zh() {
                                    format!(
                                        "官方 Java ({spec}) 自动下载失败（{err}），已回退使用本机 Java {} ({})",
                                        compat.raw_version,
                                        compat.path.display()
                                    )
                                } else {
                                    format!(
                                        "Auto-download of official Java ({spec}) failed ({err}); falling back to local Java {} ({})",
                                        compat.raw_version,
                                        compat.path.display()
                                    )
                                });
                                return Ok(compat);
                            }
                            return Err(err);
                        }
                    }
                }
            }

            // 4. Fallback to compatible or highest local Java
            select_compatible_or_fallback(&system, req.required_major).ok_or(WmlError::JavaNotFound)
        }
    }
}

/// Lists all discovered Java runtimes: WML-managed official runtimes first, then system Javas.
pub fn discover_all_javas(paths: &StoragePaths) -> Vec<DiscoveredJava> {
    let mut out = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for rec in list_managed_runtimes(paths) {
        if seen_paths.insert(rec.java_executable.clone()) {
            out.push(DiscoveredJava {
                source: JavaSource::Managed,
                component: Some(rec.component),
                major_version: rec.major_version,
                raw_version: rec.version_name,
                path: rec.java_executable,
            });
        }
    }

    for rt in probe_system_javas() {
        if seen_paths.insert(rt.path.clone()) {
            out.push(DiscoveredJava {
                source: JavaSource::System,
                component: None,
                major_version: rt.major_version,
                raw_version: rt.raw_version,
                path: rt.path,
            });
        }
    }

    out
}

/// Legacy synchronous Java resolver kept for simple local-only lookups.
pub fn resolve_java(explicit: Option<&Path>, required_major: u32) -> Result<JavaRuntime> {
    if let Some(path) = explicit {
        let rt = probe_java(path)?;
        if rt.major_version < required_major {
            warn!(
                found = rt.major_version,
                required = required_major,
                path = %rt.path.display(),
                "specified Java version is older than required"
            );
        }
        return Ok(rt);
    }

    let probed = probe_system_javas();
    if probed.is_empty() {
        return Err(WmlError::JavaNotFound);
    }
    if let Some(exact) = select_exact_major(&probed, required_major) {
        return Ok(exact);
    }
    select_compatible_or_fallback(&probed, required_major).ok_or(WmlError::JavaNotFound)
}

fn find_managed_match(
    paths: &StoragePaths,
    required_component: Option<&str>,
    required_major: u32,
) -> Option<JavaRuntime> {
    let managed = list_managed_runtimes(paths);
    if let Some(comp) = required_component.filter(|s| !s.trim().is_empty()) {
        if let Some(rec) = managed.iter().find(|r| r.component == comp) {
            if let Ok(rt) = probe_java(&rec.java_executable) {
                return Some(rt);
            }
        }
    }
    for rec in managed {
        if rec.major_version == required_major {
            if let Ok(rt) = probe_java(&rec.java_executable) {
                return Some(rt);
            }
        }
    }
    None
}

pub fn select_exact_major(candidates: &[JavaRuntime], required_major: u32) -> Option<JavaRuntime> {
    candidates
        .iter()
        .find(|rt| rt.major_version == required_major)
        .cloned()
}

pub fn select_compatible_or_fallback(
    candidates: &[JavaRuntime],
    required_major: u32,
) -> Option<JavaRuntime> {
    if candidates.is_empty() {
        return None;
    }
    // Lowest version >= required_major
    let mut compatible: Vec<&JavaRuntime> = candidates
        .iter()
        .filter(|rt| rt.major_version >= required_major)
        .collect();
    compatible.sort_by_key(|rt| rt.major_version);
    if let Some(best) = compatible.first() {
        return Some((*best).clone());
    }
    // Highest available with warning
    let mut all: Vec<&JavaRuntime> = candidates.iter().collect();
    all.sort_by_key(|rt| std::cmp::Reverse(rt.major_version));
    let fallback = all[0].clone();
    warn!(
        found = fallback.major_version,
        required = required_major,
        path = %fallback.path.display(),
        "no Java runtime satisfies required major version; using best available"
    );
    Some(fallback)
}

fn probe_system_javas() -> Vec<JavaRuntime> {
    let candidates = collect_java_candidates();
    let mut probed = Vec::new();
    for cand in candidates {
        if let Ok(rt) = probe_java(&cand) {
            debug!(
                path = %rt.path.display(),
                major = rt.major_version,
                "discovered Java runtime"
            );
            probed.push(rt);
        }
    }
    probed
}

pub fn probe_java(path: &Path) -> Result<JavaRuntime> {
    if !path.is_file() {
        return Err(WmlError::InvalidJava {
            path: path.to_path_buf(),
            reason: "file does not exist".into(),
        });
    }

    let output = Command::new(path)
        .arg("-version")
        .output()
        .map_err(|e| WmlError::InvalidJava {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;

    if !output.status.success() {
        return Err(WmlError::InvalidJava {
            path: path.to_path_buf(),
            reason: format!("exited with status {}", output.status),
        });
    }

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let (major, raw) = parse_java_version(&combined).ok_or_else(|| WmlError::InvalidJava {
        path: path.to_path_buf(),
        reason: "could not parse `java -version` output".into(),
    })?;

    Ok(JavaRuntime {
        path: path.to_path_buf(),
        major_version: major,
        raw_version: raw,
    })
}

pub fn parse_java_version(output: &str) -> Option<(u32, String)> {
    let re = Regex::new(r#"version\s+"([^"]+)""#).ok()?;
    let cap = re.captures(output)?;
    let raw = cap.get(1)?.as_str().to_string();
    let major = parse_major_from_version_str(&raw)?;
    Some((major, raw))
}

fn parse_major_from_version_str(ver: &str) -> Option<u32> {
    let parts: Vec<&str> = ver.split(['.', '_', '-', '+']).collect();
    let first: u32 = parts.first()?.parse().ok()?;
    if first == 1 {
        parts.get(1)?.parse().ok()
    } else {
        Some(first)
    }
}

fn collect_java_candidates() -> Vec<PathBuf> {
    let exe_name = if cfg!(windows) { "java.exe" } else { "java" };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push_unique = |p: PathBuf| {
        if p.is_file() && seen.insert(p.clone()) {
            out.push(p);
        }
    };

    // 1. JAVA_HOME
    if let Some(java_home) = env::var_os("JAVA_HOME") {
        push_unique(PathBuf::from(java_home).join("bin").join(exe_name));
    }

    // 2. PATH via `which` (system default Java)
    if let Ok(paths) = which::which_all(exe_name) {
        for p in paths {
            push_unique(p);
        }
    }

    // 3. Common OS JDK installation roots (pure filesystem checks, no OS-specific crates)
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    if let Some(h) = &home {
        for user_root in [
            h.join(".jdks"),
            h.join(".sdkman").join("candidates").join("java"),
            h.join(".gradle").join("jdks"),
        ] {
            if let Ok(entries) = std::fs::read_dir(&user_root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    push_unique(p.join("bin").join(exe_name));
                    push_unique(p.join("Contents").join("Home").join("bin").join(exe_name));
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        for base in ["/usr/lib/jvm", "/usr/java", "/opt/java", "/usr/lib64/jvm"] {
            if let Ok(entries) = std::fs::read_dir(base) {
                for entry in entries.flatten() {
                    push_unique(entry.path().join("bin").join(exe_name));
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut bases = vec![PathBuf::from("/Library/Java/JavaVirtualMachines")];
        if let Some(h) = &home {
            bases.push(h.join("Library").join("Java").join("JavaVirtualMachines"));
        }
        for base in bases {
            if let Ok(entries) = std::fs::read_dir(base) {
                for entry in entries.flatten() {
                    push_unique(
                        entry
                            .path()
                            .join("Contents")
                            .join("Home")
                            .join("bin")
                            .join(exe_name),
                    );
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let vendors = [
            "Java",
            "Eclipse Adoptium",
            "AdoptOpenJDK",
            "Microsoft",
            "Zulu",
            "BellSoft",
            "Amazon Corretto",
            "Semeru",
            "SapMachine",
            "GraalVM",
            "Liberica",
            "OpenJDK",
            "Oracle",
        ];
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(pf) = env::var_os(env_key) {
                for vendor in vendors {
                    let dir = PathBuf::from(&pf).join(vendor);
                    if let Ok(entries) = std::fs::read_dir(&dir) {
                        for entry in entries.flatten() {
                            let p = entry.path();
                            push_unique(p.join("bin").join(exe_name));
                            // Some installers nest one extra directory (e.g. jdk-21/jdk-21.0.x/bin/java.exe)
                            if let Ok(sub_entries) = std::fs::read_dir(&p) {
                                for sub in sub_entries.flatten() {
                                    push_unique(sub.path().join("bin").join(exe_name));
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let programs = PathBuf::from(&local).join("Programs");
            for vendor in vendors {
                let dir = programs.join(vendor);
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        push_unique(entry.path().join("bin").join(exe_name));
                    }
                }
            }
        }
        if let Some(h) = &home {
            let scoop = h.join("scoop").join("apps");
            if let Ok(entries) = std::fs::read_dir(&scoop) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.contains("jdk") || name.contains("java") || name.contains("temurin") || name.contains("zulu") || name.contains("corretto") {
                        push_unique(entry.path().join("current").join("bin").join(exe_name));
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_8_and_java_21_versions() {
        let java8 = r#"java version "1.8.0_402"
Java(TM) SE Runtime Environment"#;
        assert_eq!(parse_java_version(java8), Some((8, "1.8.0_402".into())));

        let java21 = r#"openjdk version "21.0.5" 2024-10-15
OpenJDK Runtime Environment"#;
        assert_eq!(parse_java_version(java21), Some((21, "21.0.5".into())));
    }

    #[test]
    fn selects_exact_major_before_higher_compatible_versions() {
        let candidates = vec![
            JavaRuntime {
                path: PathBuf::from("/jdk21/bin/java"),
                major_version: 21,
                raw_version: "21.0.5".into(),
            },
            JavaRuntime {
                path: PathBuf::from("/jdk8/bin/java"),
                major_version: 8,
                raw_version: "1.8.0_402".into(),
            },
            JavaRuntime {
                path: PathBuf::from("/jdk17/bin/java"),
                major_version: 17,
                raw_version: "17.0.12".into(),
            },
        ];

        assert_eq!(
            select_exact_major(&candidates, 8).unwrap().major_version,
            8
        );
        assert_eq!(
            select_exact_major(&candidates, 17).unwrap().major_version,
            17
        );
        assert!(select_exact_major(&candidates, 16).is_none());
        // Compatible fallback for 16 picks lowest >= 16 -> 17
        assert_eq!(
            select_compatible_or_fallback(&candidates, 16)
                .unwrap()
                .major_version,
            17
        );
    }
}
