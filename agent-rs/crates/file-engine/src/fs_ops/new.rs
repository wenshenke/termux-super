//! Create new entries, set permissions / ownership.

use std::fs;
use std::path::Path;

use crate::error::{FileEngineError, FileEngineResult};

/// Create an empty regular file. Fails with [`FileEngineError::AlreadyExists`]
/// when the path already exists.
pub fn new_file(path: &str) -> FileEngineResult<()> {
    let p = Path::new(path);
    if p.exists() {
        return Err(FileEngineError::AlreadyExists(path.to_string()));
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
    }
    fs::write(p, b"").map_err(|e| FileEngineError::from_io_path(e, path))?;
    Ok(())
}

/// Create a directory (and parents if missing).
pub fn new_dir(path: &str) -> FileEngineResult<()> {
    let p = Path::new(path);
    if p.exists() {
        return Err(FileEngineError::AlreadyExists(path.to_string()));
    }
    fs::create_dir_all(p).map_err(|e| FileEngineError::from_io_path(e, path))?;
    Ok(())
}

/// Create a symbolic link `link_path` pointing at `target`.
pub fn new_symlink(target: &str, link_path: &str) -> FileEngineResult<()> {
    let link = Path::new(link_path);
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
    }
    if link.exists() {
        return Err(FileEngineError::AlreadyExists(link_path.to_string()));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
            .map_err(|e| FileEngineError::from_io_path(e, link_path))?;
    }
    #[cfg(not(unix))]
    {
        let _ = target;
        return Err(FileEngineError::Unsupported(
            "symlinks are not supported on this host".into(),
        ));
    }
    Ok(())
}

/// Set the Unix permission bits of `path` (lower 12 bits retained).
pub fn chmod(path: &str, mode: u32) -> FileEngineResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let p = Path::new(path);
    let meta = fs::metadata(p).map_err(|e| FileEngineError::from_io_path(e, path))?;
    let mut perm = meta.permissions();
    perm.set_mode(mode & 0o7777);
    fs::set_permissions(p, perm).map_err(|e| FileEngineError::from_io_path(e, path))?;
    Ok(())
}

/// Set owner / group of `path`. Requires Root (effective UID 0); otherwise the
/// OS returns `EPERM` which is surfaced as [`FileEngineError::PermissionDenied`].
pub fn chown(path: &str, uid: u32, gid: u32) -> FileEngineResult<()> {
    let c_path = std::ffi::CString::new(path).map_err(|_| {
        FileEngineError::InvalidArgument("path contains a trailing NUL".to_string())
    })?;
    // SAFETY: `c_path` lives for the call; libc does not retain the pointer.
    let ret = unsafe { libc::chown(c_path.as_ptr(), uid, gid) };
    if ret != 0 {
        let err = std::io::Error::last_os_error();
        return Err(FileEngineError::from_io_path(err, path));
    }
    Ok(())
}
