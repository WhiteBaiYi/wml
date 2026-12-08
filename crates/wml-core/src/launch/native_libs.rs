use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{Result, WmlError};

/// Strategy for loading native libraries (`LWJGL` or `OpenAL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NativeLibMode {
    #[default]
    Bundled,
    System,
    Custom,
}

impl fmt::Display for NativeLibMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bundled => write!(f, "bundled"),
            Self::System => write!(f, "system"),
            Self::Custom => write!(f, "custom"),
        }
    }
}

impl FromStr for NativeLibMode {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bundled" | "default" => Ok(Self::Bundled),
            "system" | "sys" => Ok(Self::System),
            "custom" => Ok(Self::Custom),
            other => Err(WmlError::Config(format!(
                "Invalid native library mode '{other}'; expected 'bundled', 'system', or 'custom'"
            ))),
        }
    }
}

/// Global `[native_libs]` defaults stored in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NativeLibsConfig {
    pub lwjgl: NativeLibMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lwjgl_path: Option<PathBuf>,
    pub openal: NativeLibMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openal_path: Option<PathBuf>,
}

/// Instance-level `[native_libs]` overrides stored in `instance.toml`.
/// Unset fields inherit from global `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InstanceNativeLibsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lwjgl: Option<NativeLibMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lwjgl_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openal: Option<NativeLibMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openal_path: Option<PathBuf>,
}

impl InstanceNativeLibsConfig {
    /// Resolves effective native library config by merging instance overrides over global defaults.
    pub fn resolve_with_global(&self, global: &NativeLibsConfig) -> NativeLibsConfig {
        let (lwjgl, lwjgl_path) = match self.lwjgl {
            Some(NativeLibMode::Custom) => (
                NativeLibMode::Custom,
                self.lwjgl_path.clone().or_else(|| global.lwjgl_path.clone()),
            ),
            Some(mode) => (mode, None),
            None => (global.lwjgl, global.lwjgl_path.clone()),
        };
        let (openal, openal_path) = match self.openal {
            Some(NativeLibMode::Custom) => (
                NativeLibMode::Custom,
                self.openal_path
                    .clone()
                    .or_else(|| global.openal_path.clone()),
            ),
            Some(mode) => (mode, None),
            None => (global.openal, global.openal_path.clone()),
        };
        NativeLibsConfig {
            lwjgl,
            lwjgl_path,
            openal,
            openal_path,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lwjgl.is_none()
            && self.lwjgl_path.is_none()
            && self.openal.is_none()
            && self.openal_path.is_none()
    }
}

/// Parsed CLI value for `--lwjgl` / `--openal`: `bundled`, `system`, `inherit`, or a custom path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeLibOverride {
    Inherit,
    Bundled,
    System,
    Custom(PathBuf),
}

impl NativeLibOverride {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(WmlError::Config(
                "Native library override cannot be empty (use 'bundled', 'system', 'inherit', or a path)"
                    .into(),
            ));
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "inherit" | "default" | "none" => Ok(Self::Inherit),
            "bundled" => Ok(Self::Bundled),
            "system" | "sys" => Ok(Self::System),
            _ => Ok(Self::Custom(PathBuf::from(trimmed))),
        }
    }
}

/// Concrete resolved native library paths and optional custom LWJGL JARs for launch.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ResolvedNativeLibs {
    pub lwjgl_mode: NativeLibMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lwjgl_library_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_lwjgl_jars: Vec<PathBuf>,
    pub openal_mode: NativeLibMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openal_lib_path: Option<PathBuf>,
}

/// Resolves configured LWJGL & OpenAL native library overrides into concrete JVM properties & JARs.
pub fn resolve_native_libs(cfg: &NativeLibsConfig) -> Result<ResolvedNativeLibs> {
    let (lwjgl_library_path, custom_lwjgl_jars) = match cfg.lwjgl {
        NativeLibMode::Bundled => (None, Vec::new()),
        NativeLibMode::System => {
            let dir = detect_system_lwjgl().ok_or_else(|| {
                WmlError::Config(
                    "Could not detect a system LWJGL library directory. Install system LWJGL or specify a custom directory with `wml inst set <target> --lwjgl <PATH>`."
                        .into(),
                )
            })?;
            let jars = collect_lwjgl_jars(&dir);
            (Some(dir), jars)
        }
        NativeLibMode::Custom => {
            let path = cfg.lwjgl_path.as_ref().ok_or_else(|| {
                WmlError::Config(
                    "LWJGL mode is 'custom' but `native_libs.lwjgl_path` is not set.".into(),
                )
            })?;
            if !path.exists() {
                return Err(WmlError::Config(format!(
                    "Configured custom LWJGL path does not exist: '{}'",
                    path.display()
                )));
            }
            let dir = if path.is_file() {
                path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.clone())
            } else {
                path.clone()
            };
            let jars = collect_lwjgl_jars(&dir);
            (Some(dir), jars)
        }
    };

    let openal_lib_path = match cfg.openal {
        NativeLibMode::Bundled => None,
        NativeLibMode::System => {
            let lib = detect_system_openal().ok_or_else(|| {
                WmlError::Config(
                    "Could not detect a system OpenAL library (OpenAL32.dll / libopenal.so* / libopenal.dylib). Install OpenAL or specify a path with `wml inst set <target> --openal <PATH>`."
                        .into(),
                )
            })?;
            Some(lib)
        }
        NativeLibMode::Custom => {
            let path = cfg.openal_path.as_ref().ok_or_else(|| {
                WmlError::Config(
                    "OpenAL mode is 'custom' but `native_libs.openal_path` is not set.".into(),
                )
            })?;
            if !path.exists() {
                return Err(WmlError::Config(format!(
                    "Configured custom OpenAL path does not exist: '{}'",
                    path.display()
                )));
            }
            if path.is_dir() {
                let found = find_openal_in_dir(path).ok_or_else(|| {
                    WmlError::Config(format!(
                        "No OpenAL shared library found inside custom directory '{}'.",
                        path.display()
                    ))
                })?;
                Some(found)
            } else {
                Some(path.clone())
            }
        }
    };

    Ok(ResolvedNativeLibs {
        lwjgl_mode: cfg.lwjgl,
        lwjgl_library_path,
        custom_lwjgl_jars,
        openal_mode: cfg.openal,
        openal_lib_path,
    })
}

/// Auto-detects a system-installed OpenAL shared library across Linux, Windows, and macOS.
pub fn detect_system_openal() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let dirs = [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/lib",
            "/lib/x86_64-linux-gnu",
            "/lib/aarch64-linux-gnu",
            "/lib64",
            "/lib",
        ];
        for dir in dirs {
            if let Some(found) = find_openal_in_dir(Path::new(dir)) {
                return Some(found);
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        let mut dirs = Vec::new();
        if let Ok(sys_root) = std::env::var("SystemRoot") {
            let root = PathBuf::from(sys_root);
            dirs.push(root.join("System32"));
            dirs.push(root.join("SysWOW64"));
        } else {
            dirs.push(PathBuf::from(r"C:\Windows\System32"));
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path_var));
        }
        for dir in dirs {
            if let Some(found) = find_openal_in_dir(&dir) {
                return Some(found);
            }
        }
        None
    }

    #[cfg(target_os = "macos")]
    {
        let direct = [
            "/opt/homebrew/opt/openal-soft/lib/libopenal.dylib",
            "/usr/local/opt/openal-soft/lib/libopenal.dylib",
            "/opt/homebrew/lib/libopenal.dylib",
            "/usr/local/lib/libopenal.dylib",
            "/System/Library/Frameworks/OpenAL.framework/OpenAL",
        ];
        for p in direct {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                return Some(pb);
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

/// Auto-detects a system-installed LWJGL native/JAR library directory across OSes.
pub fn detect_system_lwjgl() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("LWJGL_PATH") {
        let p = PathBuf::from(env_dir.trim());
        if p.is_dir() && dir_contains_lwjgl(&p) {
            return Some(p);
        }
    }

    #[cfg(target_os = "linux")]
    {
        let candidates = [
            "/usr/lib/lwjgl",
            "/usr/lib64/lwjgl",
            "/usr/share/java/lwjgl",
            "/usr/lib/x86_64-linux-gnu/jni",
            "/usr/lib/aarch64-linux-gnu/jni",
            "/usr/lib/jni",
            "/usr/local/lib/lwjgl",
        ];
        for dir in candidates {
            let p = Path::new(dir);
            if p.is_dir() && dir_contains_lwjgl(p) {
                return Some(p.to_path_buf());
            }
        }
        None
    }

    #[cfg(target_os = "macos")]
    {
        let candidates = [
            "/opt/homebrew/opt/lwjgl/lib",
            "/usr/local/opt/lwjgl/lib",
            "/opt/homebrew/lib",
            "/usr/local/lib",
        ];
        for dir in candidates {
            let p = Path::new(dir);
            if p.is_dir() && dir_contains_lwjgl(p) {
                return Some(p.to_path_buf());
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates = Vec::new();
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("lwjgl"));
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            candidates.extend(std::env::split_paths(&path_var));
        }
        for dir in candidates {
            if dir.is_dir() && dir_contains_lwjgl(&dir) {
                return Some(dir);
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn find_openal_in_dir(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let exact_names: &[&str] = if cfg!(target_os = "windows") {
        &["OpenAL32.dll", "soft_oal.dll"]
    } else if cfg!(target_os = "macos") {
        &["libopenal.dylib", "libopenal.1.dylib"]
    } else {
        &["libopenal.so.1", "libopenal.so"]
    };
    for name in exact_names {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .map(|n| {
                        let lower = n.to_string_lossy().to_ascii_lowercase();
                        lower.starts_with("libopenal.so")
                            || lower == "openal32.dll"
                            || lower == "soft_oal.dll"
                            || (lower.starts_with("libopenal") && lower.ends_with(".dylib"))
                    })
                    .unwrap_or(false)
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

fn dir_contains_lwjgl(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            (name.starts_with("liblwjgl") && (name.contains(".so") || name.ends_with(".dylib")))
                || (name.starts_with("lwjgl") && (name.ends_with(".dll") || name.ends_with(".jar")))
        })
}

/// Collects custom `lwjgl*.jar` files from a directory (and optional `jars/` subdirectory).
pub fn collect_lwjgl_jars(dir: &Path) -> Vec<PathBuf> {
    let mut jars = Vec::new();
    let search_dirs = [dir.to_path_buf(), dir.join("jars")];
    for d in search_dirs {
        if let Ok(rd) = fs::read_dir(&d) {
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
                        if name.starts_with("lwjgl") && name.ends_with(".jar") {
                            jars.push(path);
                        }
                    }
                }
            }
        }
    }
    jars.sort();
    jars.dedup();
    jars
}

/// Extracts a normalized LWJGL artifact identity from a JAR filename or Maven path.
///
/// Examples:
/// - `lwjgl-3.3.3.jar` -> `("lwjgl", None)`
/// - `lwjgl-glfw-3.3.3.jar` -> `("lwjgl-glfw", None)`
/// - `lwjgl-glfw-3.3.3-natives-linux.jar` -> `("lwjgl-glfw", Some("natives-linux"))`
/// - `lwjgl-openal.jar` -> `("lwjgl-openal", None)`
pub fn lwjgl_jar_identity(path: &Path) -> Option<(String, Option<String>)> {
    let stem = path.file_stem()?.to_string_lossy();
    let lower = stem.to_ascii_lowercase();
    if !lower.starts_with("lwjgl") {
        return None;
    }

    // Split off `-natives-...` classifier if present.
    let (without_classifier, classifier) = if let Some(idx) = lower.find("-natives-") {
        (&lower[..idx], Some(lower[idx + 1..].to_string()))
    } else {
        (lower.as_str(), None)
    };

    // Strip trailing version segment(s) starting with `-<digit>`.
    let artifact = strip_trailing_version(without_classifier);
    Some((artifact.to_string(), classifier))
}

fn strip_trailing_version(s: &str) -> &str {
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'-' && bytes[i + 1].is_ascii_digit() {
            return &s[..i];
        }
    }
    s
}

/// Replaces vanilla `org.lwjgl:*` classpath JAR entries with matching custom `lwjgl*.jar` files.
/// Returns `(updated_classpath, replaced_jars)`.
pub fn apply_custom_lwjgl_classpath(
    cp_entries: Vec<PathBuf>,
    custom_jars: &[PathBuf],
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    if custom_jars.is_empty() {
        return (cp_entries, Vec::new());
    }

    let mut custom_map: HashMap<(String, Option<String>), PathBuf> = HashMap::new();
    for jar in custom_jars {
        if let Some(id) = lwjgl_jar_identity(jar) {
            custom_map.insert(id, jar.clone());
        }
    }

    let mut out = Vec::with_capacity(cp_entries.len() + custom_jars.len());
    let mut replaced = Vec::new();
    let mut used_custom = std::collections::HashSet::new();

    for entry in cp_entries {
        let normalized = entry.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        let is_lwjgl_maven = normalized.contains("/org/lwjgl/");
        if is_lwjgl_maven {
            if let Some(id) = lwjgl_jar_identity(&entry) {
                if let Some(replacement) = custom_map.get(&id) {
                    if !out.contains(replacement) {
                        out.push(replacement.clone());
                    }
                    replaced.push(replacement.clone());
                    used_custom.insert(replacement.clone());
                    continue;
                }
            }
        }
        out.push(entry);
    }

    // Append any remaining custom LWJGL jars that didn't match an existing manifest entry
    for jar in custom_jars {
        if !used_custom.contains(jar) && !out.contains(jar) {
            out.push(jar.clone());
            replaced.push(jar.clone());
        }
    }

    (out, replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_native_lib_overrides_and_identities() {
        assert_eq!(NativeLibOverride::parse("bundled").unwrap(), NativeLibOverride::Bundled);
        assert_eq!(NativeLibOverride::parse("system").unwrap(), NativeLibOverride::System);
        assert_eq!(NativeLibOverride::parse("inherit").unwrap(), NativeLibOverride::Inherit);
        assert_eq!(
            NativeLibOverride::parse("/opt/lwjgl").unwrap(),
            NativeLibOverride::Custom(PathBuf::from("/opt/lwjgl"))
        );

        assert_eq!(
            lwjgl_jar_identity(Path::new("/lib/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar")),
            Some(("lwjgl".into(), None))
        );
        assert_eq!(
            lwjgl_jar_identity(Path::new("lwjgl-glfw-3.3.3-natives-linux.jar")),
            Some(("lwjgl-glfw".into(), Some("natives-linux".into())))
        );
        assert_eq!(
            lwjgl_jar_identity(Path::new("lwjgl-openal.jar")),
            Some(("lwjgl-openal".into(), None))
        );
    }

    #[test]
    fn replaces_vanilla_lwjgl_jars_in_classpath_with_custom_jars() {
        let tmp = tempfile::tempdir().unwrap();
        let custom_core = tmp.path().join("lwjgl-3.3.6.jar");
        let custom_glfw = tmp.path().join("lwjgl-glfw-3.3.6.jar");
        fs::write(&custom_core, b"core").unwrap();
        fs::write(&custom_glfw, b"glfw").unwrap();

        let vanilla_cp = vec![
            PathBuf::from("/data/libraries/com/google/guava/guava/32.1/guava-32.1.jar"),
            PathBuf::from("/data/libraries/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar"),
            PathBuf::from("/data/libraries/org/lwjgl/lwjgl-glfw/3.3.3/lwjgl-glfw-3.3.3.jar"),
            PathBuf::from("/data/libraries/org/lwjgl/lwjgl-stb/3.3.3/lwjgl-stb-3.3.3.jar"),
        ];

        let custom_jars = collect_lwjgl_jars(tmp.path());
        let (merged, replaced) = apply_custom_lwjgl_classpath(vanilla_cp, &custom_jars);

        assert!(merged.contains(&custom_core));
        assert!(merged.contains(&custom_glfw));
        assert!(!merged
            .iter()
            .any(|p| p.to_string_lossy().contains("lwjgl-3.3.3.jar")));
        assert!(!merged
            .iter()
            .any(|p| p.to_string_lossy().contains("lwjgl-glfw-3.3.3.jar")));
        // Non-overridden lwjgl-stb stays intact
        assert!(merged
            .iter()
            .any(|p| p.to_string_lossy().contains("lwjgl-stb-3.3.3.jar")));
        assert_eq!(replaced.len(), 2);
    }
}
