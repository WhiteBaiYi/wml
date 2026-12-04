use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use tracing::{debug, warn};

use crate::error::{Result, WmlError};

#[derive(Debug, Clone)]
pub struct JavaRuntime {
    pub path: PathBuf,
    pub major_version: u32,
    pub raw_version: String,
}

/// Discovers a suitable Java executable across Windows, Linux, and macOS.
/// Preference order:
/// 1. Explicit path (`--java`, instance override, or config `java_path`)
/// 2. Best matching JDK among `JAVA_HOME`, `PATH`, and common OS install directories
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

    if probed.is_empty() {
        return Err(WmlError::JavaNotFound);
    }

    // 1. Exact major version match (best for legacy MC 1.12.2 needing Java 8 vs 1.21 needing 21).
    if let Some(exact) = probed.iter().find(|rt| rt.major_version == required_major) {
        return Ok(exact.clone());
    }

    // 2. For modern Java (>= 16), pick the lowest version >= required_major; for Java 8 prefer 8..=17.
    let mut compatible: Vec<&JavaRuntime> = probed
        .iter()
        .filter(|rt| rt.major_version >= required_major)
        .collect();
    compatible.sort_by_key(|rt| rt.major_version);
    if let Some(best) = compatible.first() {
        return Ok((*best).clone());
    }

    // 3. Fallback to highest available Java with a warning.
    probed.sort_by_key(|rt| std::cmp::Reverse(rt.major_version));
    let fallback = probed[0].clone();
    warn!(
        found = fallback.major_version,
        required = required_major,
        path = %fallback.path.display(),
        "no Java runtime satisfies required major version; using best available"
    );
    Ok(fallback)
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

    // 2. PATH via `which`
    if let Ok(paths) = which::which_all(exe_name) {
        for p in paths {
            push_unique(p);
        }
    }

    // 3. Common OS JDK installation roots (pure filesystem checks, no OS-specific crates)
    #[cfg(target_os = "linux")]
    {
        for base in ["/usr/lib/jvm", "/usr/java", "/opt/java"] {
            if let Ok(entries) = std::fs::read_dir(base) {
                for entry in entries.flatten() {
                    push_unique(entry.path().join("bin").join(exe_name));
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let base = Path::new("/Library/Java/JavaVirtualMachines");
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

    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(pf) = env::var_os(env_key) {
                for vendor in ["Java", "Eclipse Adoptium", "Microsoft", "Zulu", "BellSoft"] {
                    let dir = PathBuf::from(&pf).join(vendor);
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for entry in entries.flatten() {
                            push_unique(entry.path().join("bin").join(exe_name));
                        }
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
}
