//! Filesystem helpers: atomic writes (write `.tmp` + rename + best-effort
//! fsync), mtime tracking and corrupt-file backup (design 11.2).

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::{StoreError, StoreResult};

/// Write `contents` to `path` atomically: write to a sibling `.tmp` file,
/// fsync it, then rename over the target. Directory fsync is best-effort.
pub fn atomic_write(path: &Path, contents: &[u8]) -> StoreResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
        }
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents).map_err(|e| StoreError::io(&tmp, e))?;
    if let Ok(file) = fs::File::open(&tmp) {
        let _ = file.sync_all();
    }
    fs::rename(&tmp, path).map_err(|e| StoreError::io(path, e))?;
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Serialize a value as pretty JSON and write it atomically.
pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> StoreResult<()> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| StoreError::config(format!("serialize {}: {e}", path.display())))?;
    atomic_write(path, text.as_bytes())
}

/// Back up an existing file to `<path>.bak` (overwriting any previous backup).
pub fn backup_corrupt(path: &Path) -> StoreResult<()> {
    let bak = path.with_extension("json.bak");
    match fs::copy(path, &bak) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StoreError::io(path, e)),
    }
}

/// Read a JSON document.
///
/// - Missing file → `T::default()`.
/// - Malformed JSON → back up the corrupt file to `.bak`, then fall back to
///   `T::default()` (design 11.2).
pub fn read_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> StoreResult<T> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(StoreError::io(path, e)),
    };
    match serde_json::from_str::<T>(&text) {
        Ok(value) => Ok(value),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "corrupt JSON config; backing up and falling back to defaults");
            backup_corrupt(path)?;
            Ok(T::default())
        }
    }
}

/// Modification time of a file, if it exists.
pub fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}
