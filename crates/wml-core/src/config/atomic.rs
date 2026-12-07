use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Result, WmlError};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Ensures a private secrets directory exists with restrictive permissions (`0700` on Unix).
pub fn ensure_secret_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|e| WmlError::io_path(dir, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o700);
        fs::set_permissions(dir, perms).map_err(|e| WmlError::io_path(dir, e))?;
    }
    Ok(())
}

/// Atomically writes UTF-8 text to `path` via same-directory temp file + `sync_all()` + `rename`.
pub fn atomic_write_str(path: &Path, content: &str) -> Result<()> {
    atomic_write_bytes(path, content.as_bytes())
}

/// Atomically writes bytes to `path` via same-directory temp file + `sync_all()` + `rename`.
pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<()> {
    atomic_write_inner(path, data, false)
}

/// Atomically writes sensitive bytes to `path`, enforcing restrictive `0600` permissions on Unix
/// from the moment the temporary file is created.
pub fn atomic_write_secret_bytes(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_secret_dir(parent)?;
        }
    }
    atomic_write_inner(path, data, true)
}

fn atomic_write_inner(path: &Path, data: &[u8], secret: bool) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        if secret {
            ensure_secret_dir(parent)?;
        } else {
            fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
    }

    let tmp_path = temp_sibling_path(path);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if secret {
            opts.mode(0o600);
        }
    }

    let write_res = (|| -> std::io::Result<()> {
        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(WmlError::io_path(&tmp_path, err));
    }

    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(WmlError::io_path(path, rename_err));
    }

    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }

    Ok(())
}

fn temp_sibling_path(target: &Path) -> PathBuf {
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let pid = std::process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.tmp.{pid}.{seq}");
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_creates_and_replaces_without_leaving_temp_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let target = tmp.path().join("nested").join("config.toml");

        atomic_write_str(&target, "schema_version = 1\n").expect("first write");
        assert_eq!(fs::read_to_string(&target).expect("read"), "schema_version = 1\n");

        atomic_write_str(&target, "schema_version = 2\n").expect("overwrite");
        assert_eq!(fs::read_to_string(&target).expect("read"), "schema_version = 2\n");

        let entries: Vec<_> = fs::read_dir(target.parent().unwrap())
            .expect("readdir")
            .flatten()
            .collect();
        assert_eq!(entries.len(), 1, "no temporary files should remain");
    }
}
