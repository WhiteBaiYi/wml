use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tracing::debug;
use zip::ZipArchive;

use crate::download::{Checksum, DownloadTask, MirrorConfig};
use crate::error::{Result, WmlError};
use crate::minecraft::rules::RuleContext;
use crate::minecraft::version::{Library, VersionMetadata};

/// Parsed Maven coordinate `group:artifact:version[:classifier][@extension]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MavenCoordinate {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub extension: String,
}

impl MavenCoordinate {
    pub fn parse(raw: &str) -> Result<Self> {
        let (coords, extension) = match raw.split_once('@') {
            Some((c, ext)) => (c, ext.to_string()),
            None => (raw, "jar".to_string()),
        };

        let parts: Vec<&str> = coords.split(':').collect();
        if parts.len() < 3 || parts.len() > 4 {
            return Err(WmlError::Loader {
                loader: "maven".into(),
                message: format!("Invalid Maven coordinate '{raw}'"),
            });
        }

        Ok(Self {
            group: parts[0].to_string(),
            artifact: parts[1].to_string(),
            version: parts[2].to_string(),
            classifier: parts.get(3).map(|s| (*s).to_string()),
            extension,
        })
    }

    pub fn relative_path(&self) -> String {
        let group_path = self.group.replace('.', "/");
        match &self.classifier {
            Some(cls) => format!(
                "{group_path}/{}/{}/{}-{}-{}.{}",
                self.artifact, self.version, self.artifact, self.version, cls, self.extension
            ),
            None => format!(
                "{group_path}/{}/{}/{}-{}.{}",
                self.artifact, self.version, self.artifact, self.version, self.extension
            ),
        }
    }

    /// Deduplication key (`group:artifact[:classifier]`) ignoring version so newer loader libs win.
    pub fn identity_key(&self) -> String {
        match &self.classifier {
            Some(cls) => format!("{}:{}:{cls}", self.group, self.artifact),
            None => format!("{}:{}", self.group, self.artifact),
        }
    }
}

pub fn maven_identity(raw: &str) -> Option<String> {
    MavenCoordinate::parse(raw).ok().map(|c| c.identity_key())
}

#[derive(Debug, Clone)]
pub struct ResolvedNative {
    pub jar_path: PathBuf,
    pub exclude_prefixes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedLibraries {
    pub download_tasks: Vec<DownloadTask>,
    pub classpath_jars: Vec<PathBuf>,
    pub native_jars: Vec<ResolvedNative>,
}

/// Resolves all libraries required for the current OS/arch, returning download tasks,
/// classpath JARs, and version-specific native JARs to extract.
pub fn resolve_libraries(
    version: &VersionMetadata,
    libraries_dir: &Path,
    rule_ctx: &RuleContext,
    mirror: &MirrorConfig,
) -> Result<ResolvedLibraries> {
    let mut download_tasks = Vec::new();
    let mut classpath_jars = Vec::new();
    let mut native_jars = Vec::new();
    let mut seen_cp = HashSet::new();
    let mut seen_dl = HashSet::new();

    for lib in &version.libraries {
        if !rule_ctx.allows(lib.rules.as_deref()) {
            continue;
        }

        // 1. Main artifact (either in `downloads.artifact` or inferred from Maven coordinate).
        let is_legacy_natives_only = lib.natives.is_some()
            && lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .is_none();

        if !is_legacy_natives_only {
            let (rel_path, urls, checksum, expected_size) = resolve_main_artifact(lib, mirror)?;
            let dest = libraries_dir.join(&rel_path);

            if !urls.is_empty() && seen_dl.insert(dest.clone()) {
                download_tasks.push(DownloadTask {
                    urls,
                    dest: dest.clone(),
                    checksum,
                    label: lib.name.clone(),
                    expected_size,
                });
            }

            if is_modern_native_jar(&lib.name) {
                native_jars.push(ResolvedNative {
                    jar_path: dest.clone(),
                    exclude_prefixes: lib
                        .extract
                        .as_ref()
                        .map(|e| e.exclude.clone())
                        .unwrap_or_else(|| vec!["META-INF/".to_string()]),
                });
            }

            if seen_cp.insert(dest.clone()) {
                classpath_jars.push(dest);
            }
        }

        // 2. Legacy classifier natives (MC <= 1.18.2).
        if let Some(natives_map) = &lib.natives {
            if let Some(classifier_tmpl) = natives_map.get(&rule_ctx.os_name) {
                let classifier = classifier_tmpl.replace("${arch}", rule_ctx.arch_bits());
                if let Some(artifact) = lib
                    .downloads
                    .as_ref()
                    .and_then(|d| d.classifiers.as_ref())
                    .and_then(|c| c.get(&classifier))
                {
                    let rel_path = match &artifact.path {
                        Some(p) if !p.is_empty() => p.clone(),
                        _ => {
                            let mut coord = MavenCoordinate::parse(&lib.name)?;
                            coord.classifier = Some(classifier.clone());
                            coord.relative_path()
                        }
                    };
                    let dest = libraries_dir.join(&rel_path);
                    let primary = mirror.rewrite_mojang_url(&artifact.url);
                    let mut urls = vec![primary];
                    if urls[0] != artifact.url {
                        urls.push(artifact.url.clone());
                    }

                    if seen_dl.insert(dest.clone()) {
                        download_tasks.push(DownloadTask {
                            urls,
                            dest: dest.clone(),
                            checksum: artifact.sha1.clone().map(Checksum::Sha1),
                            label: format!("{}:{}", lib.name, classifier),
                            expected_size: artifact.size,
                        });
                    }

                    native_jars.push(ResolvedNative {
                        jar_path: dest,
                        exclude_prefixes: lib
                            .extract
                            .as_ref()
                            .map(|e| e.exclude.clone())
                            .unwrap_or_else(|| vec!["META-INF/".to_string()]),
                    });
                }
            }
        }
    }

    Ok(ResolvedLibraries {
        download_tasks,
        classpath_jars,
        native_jars,
    })
}

fn resolve_main_artifact(
    lib: &Library,
    mirror: &MirrorConfig,
) -> Result<(String, Vec<String>, Option<Checksum>, Option<u64>)> {
    if let Some(artifact) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
        let rel_path = match &artifact.path {
            Some(p) if !p.is_empty() => p.clone(),
            _ => MavenCoordinate::parse(&lib.name)?.relative_path(),
        };
        let mut urls = Vec::new();
        if !artifact.url.is_empty() {
            let rewritten = mirror.rewrite_maven_url(&mirror.rewrite_mojang_url(&artifact.url));
            urls.push(rewritten.clone());
            if rewritten != artifact.url {
                urls.push(artifact.url.clone());
            }
        } else {
            // Some Forge/NeoForge libraries leave `url` empty when bundled inside the installer jar.
            urls.extend(fallback_maven_urls(&rel_path, lib.url.as_deref(), mirror));
        }
        return Ok((
            rel_path,
            urls,
            artifact.sha1.clone().map(Checksum::Sha1),
            artifact.size,
        ));
    }

    let coord = MavenCoordinate::parse(&lib.name)?;
    let rel_path = coord.relative_path();
    let urls = fallback_maven_urls(&rel_path, lib.url.as_deref(), mirror);
    Ok((rel_path, urls, None, None))
}

pub fn fallback_maven_urls(
    rel_path: &str,
    explicit_repo: Option<&str>,
    mirror: &MirrorConfig,
) -> Vec<String> {
    let mut raw_bases: Vec<String> = Vec::new();
    if let Some(base) = explicit_repo {
        if !base.trim().is_empty() {
            raw_bases.push(base.trim_end_matches('/').to_string());
        }
    }
    raw_bases.push("https://libraries.minecraft.net".to_string());
    raw_bases.push("https://maven.fabricmc.net".to_string());
    raw_bases.push("https://maven.neoforged.net/releases".to_string());
    raw_bases.push("https://maven.minecraftforge.net".to_string());
    raw_bases.push("https://repo1.maven.org/maven2".to_string());

    let mut urls = Vec::new();
    for base in raw_bases {
        let orig = format!("{base}/{rel_path}");
        let mirrored = mirror.rewrite_maven_url(&orig);
        if !urls.contains(&mirrored) {
            urls.push(mirrored);
        }
        if !urls.contains(&orig) {
            urls.push(orig);
        }
    }
    urls
}

fn is_modern_native_jar(maven_name: &str) -> bool {
    maven_name.contains(":natives-")
}

/// Extracts native shared libraries (`.dll`, `.so`, `.dylib`, `.jnilib`) exclusively from
/// the current version's resolved native JARs into `natives_output_dir`.
pub fn extract_natives(native_jars: &[ResolvedNative], natives_output_dir: &Path) -> Result<usize> {
    fs::create_dir_all(natives_output_dir)
        .map_err(|e| WmlError::io_path(natives_output_dir, e))?;

    let mut extracted_count = 0usize;
    let allowed_exts: &[&str] = match std::env::consts::OS {
        "windows" => &[".dll"],
        "macos" => &[".dylib", ".jnilib"],
        _ => &[".so"],
    };

    for native in native_jars {
        if !native.jar_path.is_file() {
            debug!(path = %native.jar_path.display(), "native jar missing on disk, skipping");
            continue;
        }
        let file = File::open(&native.jar_path)
            .map_err(|e| WmlError::io_path(&native.jar_path, e))?;
        let mut archive = ZipArchive::new(file).map_err(|e| WmlError::Archive {
            context: native.jar_path.display().to_string(),
            message: e.to_string(),
        })?;

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| WmlError::Archive {
                context: native.jar_path.display().to_string(),
                message: e.to_string(),
            })?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            if native
                .exclude_prefixes
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let is_native_binary = allowed_exts.iter().any(|ext| lower.ends_with(ext));
            if !is_native_binary {
                continue;
            }
            let Some(file_name) = Path::new(&name).file_name() else {
                continue;
            };
            let out_path = natives_output_dir.join(file_name);
            let mut out_file =
                File::create(&out_path).map_err(|e| WmlError::io_path(&out_path, e))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| WmlError::io_path(&out_path, e))?;
            extracted_count += 1;
        }
    }

    Ok(extracted_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_maven_coordinates_with_classifier_and_extension() {
        let c1 = MavenCoordinate::parse("org.lwjgl:lwjgl:3.3.3:natives-linux").expect("parse");
        assert_eq!(
            c1.relative_path(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"
        );
        assert_eq!(c1.identity_key(), "org.lwjgl:lwjgl:natives-linux");

        let c2 = MavenCoordinate::parse("net.minecraftforge:forge:1.20.1-47.3.0:universal@zip")
            .expect("parse");
        assert_eq!(
            c2.relative_path(),
            "net/minecraftforge/forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-universal.zip"
        );
    }
}
