use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use tar::Archive as TarArchive;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::error::{Result, WmlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    TarGz,
    Tar,
    SevenZip,
}

impl ArchiveFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
            Self::Tar => "tar",
            Self::SevenZip => "7z",
        }
    }
}

/// Detects archive format by inspecting magic bytes first, falling back to file extension.
pub fn detect_archive_format(path: &Path) -> Result<ArchiveFormat> {
    let mut file = File::open(path).map_err(|e| WmlError::io_path(path, e))?;
    let mut header = [0u8; 265];
    let n = file
        .read(&mut header)
        .map_err(|e| WmlError::io_path(path, e))?;

    // ZIP / MRPACK / JAR: PK\x03\x04 or PK\x05\x06 (empty zip)
    if n >= 4 && &header[0..4] == b"PK\x03\x04" || (n >= 4 && &header[0..4] == b"PK\x05\x06") {
        return Ok(ArchiveFormat::Zip);
    }
    // 7-Zip: 37 7A BC AF 27 1C
    if n >= 6 && header[0..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
        return Ok(ArchiveFormat::SevenZip);
    }
    // GZIP (tar.gz / tgz): 1F 8B
    if n >= 2 && header[0..2] == [0x1F, 0x8B] {
        return Ok(ArchiveFormat::TarGz);
    }
    // USTAR TAR: "ustar" at offset 257
    if n >= 262 && &header[257..262] == b"ustar" {
        return Ok(ArchiveFormat::Tar);
    }

    // Fallback to extension
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name.ends_with(".zip") || name.ends_with(".mrpack") || name.ends_with(".jar") {
        Ok(ArchiveFormat::Zip)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Ok(ArchiveFormat::TarGz)
    } else if name.ends_with(".tar") {
        Ok(ArchiveFormat::Tar)
    } else if name.ends_with(".7z") {
        Ok(ArchiveFormat::SevenZip)
    } else {
        Err(WmlError::Archive {
            context: path.display().to_string(),
            message: "unsupported archive format (supported: .zip, .mrpack, .tar.gz, .tgz, .tar, .7z)"
                .into(),
        })
    }
}

/// Safely joins an archive-relative path onto `dest_root`, preventing Zip-Slip directory traversal.
pub fn safe_extract_path(dest_root: &Path, entry_rel: &str) -> Result<PathBuf> {
    let normalized = entry_rel.replace('\\', "/");
    let mut out = dest_root.to_path_buf();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(WmlError::UnsafeArchivePath {
                    entry: entry_rel.to_string(),
                });
            }
        }
    }
    Ok(out)
}

/// Extracts any supported archive (`.zip`, `.mrpack`, `.tar.gz`, `.tgz`, `.tar`, `.7z`) safely into `dest_dir`.
pub fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<ArchiveFormat> {
    let format = detect_archive_format(archive_path)?;
    fs::create_dir_all(dest_dir).map_err(|e| WmlError::io_path(dest_dir, e))?;

    match format {
        ArchiveFormat::Zip => extract_zip(archive_path, dest_dir)?,
        ArchiveFormat::TarGz => extract_tar_gz(archive_path, dest_dir)?,
        ArchiveFormat::Tar => extract_tar(archive_path, dest_dir)?,
        ArchiveFormat::SevenZip => extract_7z(archive_path, dest_dir)?,
    }

    Ok(format)
}

fn extract_zip(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path).map_err(|e| WmlError::io_path(archive_path, e))?;
    let mut zip = ZipArchive::new(file).map_err(|e| WmlError::Archive {
        context: archive_path.display().to_string(),
        message: e.to_string(),
    })?;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| WmlError::Archive {
            context: archive_path.display().to_string(),
            message: e.to_string(),
        })?;
        let out_path = safe_extract_path(dest_dir, entry.name())?;
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| WmlError::io_path(&out_path, e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
            }
            let mut out_file =
                File::create(&out_path).map_err(|e| WmlError::io_path(&out_path, e))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| WmlError::io_path(&out_path, e))?;
        }
    }
    Ok(())
}

fn extract_tar_gz(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path).map_err(|e| WmlError::io_path(archive_path, e))?;
    let gz = GzDecoder::new(file);
    extract_tar_reader(TarArchive::new(gz), archive_path, dest_dir)
}

fn extract_tar(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path).map_err(|e| WmlError::io_path(archive_path, e))?;
    extract_tar_reader(TarArchive::new(file), archive_path, dest_dir)
}

fn extract_tar_reader<R: Read>(
    mut archive: TarArchive<R>,
    archive_path: &Path,
    dest_dir: &Path,
) -> Result<()> {
    let entries = archive.entries().map_err(|e| WmlError::Archive {
        context: archive_path.display().to_string(),
        message: e.to_string(),
    })?;
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| WmlError::Archive {
            context: archive_path.display().to_string(),
            message: e.to_string(),
        })?;
        let rel = entry
            .path()
            .map_err(|e| WmlError::Archive {
                context: archive_path.display().to_string(),
                message: e.to_string(),
            })?
            .to_string_lossy()
            .into_owned();
        let out_path = safe_extract_path(dest_dir, &rel)?;
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| WmlError::io_path(&out_path, e))?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
            }
            let mut out_file =
                File::create(&out_path).map_err(|e| WmlError::io_path(&out_path, e))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| WmlError::io_path(&out_path, e))?;
        }
    }
    Ok(())
}

fn extract_7z(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let dest_owned = dest_dir.to_path_buf();
    sevenz_rust::decompress_file_with_extract_fn(archive_path, dest_dir, move |entry, reader, _| {
        let out_path = safe_extract_path(&dest_owned, entry.name())
            .map_err(|e| sevenz_rust::Error::Other(e.to_string().into()))?;
        if entry.is_directory() {
            fs::create_dir_all(&out_path)
                .map_err(|e| sevenz_rust::Error::Io(e, out_path.display().to_string().into()))?;
            return Ok(true);
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| sevenz_rust::Error::Io(e, parent.display().to_string().into()))?;
        }
        let mut out_file = File::create(&out_path)
            .map_err(|e| sevenz_rust::Error::Io(e, out_path.display().to_string().into()))?;
        std::io::copy(reader, &mut out_file)
            .map_err(|e| sevenz_rust::Error::Io(e, out_path.display().to_string().into()))?;
        Ok(true)
    })
    .map_err(|e| WmlError::Archive {
        context: archive_path.display().to_string(),
        message: e.to_string(),
    })
}

/// Recursively copies all files from `src_dir` into `dest_dir`.
pub fn copy_dir_recursive(src_dir: &Path, dest_dir: &Path) -> Result<usize> {
    if !src_dir.is_dir() {
        return Ok(0);
    }
    let mut copied = 0usize;
    for entry in WalkDir::new(src_dir).into_iter().filter_map(|e| e.ok()) {
        let rel = entry
            .path()
            .strip_prefix(src_dir)
            .map_err(|e| WmlError::Modpack(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest_dir.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| WmlError::io_path(&target, e))?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
            }
            fs::copy(entry.path(), &target).map_err(|e| WmlError::io_path(&target, e))?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn rejects_zip_slip_paths() {
        let root = Path::new("/tmp/safe-root");
        assert!(safe_extract_path(root, "mods/foo.jar").is_ok());
        assert!(safe_extract_path(root, "../evil.txt").is_err());
        assert!(safe_extract_path(root, "mods/../../evil.txt").is_err());
        assert!(safe_extract_path(root, "/etc/passwd").is_err());
    }

    #[test]
    fn extracts_zip_and_tar_gz_archives() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // 1. Test ZIP
        let zip_path = tmp.path().join("pack.mrpack");
        {
            let f = File::create(&zip_path).expect("create zip");
            let mut w = ZipWriter::new(f);
            w.start_file("hello.txt", SimpleFileOptions::default())
                .expect("start");
            w.write_all(b"zip-ok").expect("write");
            w.finish().expect("finish");
        }
        let zip_out = tmp.path().join("zip_out");
        let fmt = extract_archive(&zip_path, &zip_out).expect("extract zip");
        assert_eq!(fmt, ArchiveFormat::Zip);
        assert_eq!(
            fs::read_to_string(zip_out.join("hello.txt")).expect("read"),
            "zip-ok"
        );

        // 2. Test TAR.GZ
        let tgz_path = tmp.path().join("pack.tar.gz");
        {
            let f = File::create(&tgz_path).expect("create tgz");
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let data = b"tgz-ok";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder
                .append_data(&mut header, "nested/info.txt", &data[..])
                .expect("append");
            builder.finish().expect("finish");
        }
        let tgz_out = tmp.path().join("tgz_out");
        let fmt2 = extract_archive(&tgz_path, &tgz_out).expect("extract tgz");
        assert_eq!(fmt2, ArchiveFormat::TarGz);
        assert_eq!(
            fs::read_to_string(tgz_out.join("nested/info.txt")).expect("read"),
            "tgz-ok"
        );
    }
}
