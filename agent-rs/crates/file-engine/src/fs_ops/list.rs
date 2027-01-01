//! Directory listing and single-path stat operations.

use std::fs;
use std::path::Path;

use crate::error::{FileEngineError, FileEngineResult};

use super::entry::{sort_entries, FileEntry, SortOrder};

/// List the entries of `path`.
///
/// - Missing path → [`FileEngineError::NotFound`].
/// - Existing entry that is not a directory → [`FileEngineError::InvalidArgument`].
/// - Permission denied is propagated as [`FileEngineError::PermissionDenied`].
///
/// Hidden entries are included by default; pass `include_hidden = false` to
/// filter names starting with `.`.
pub fn list_dir(
    path: &str,
    order: SortOrder,
    include_hidden: bool,
) -> FileEngineResult<Vec<FileEntry>> {
    let p = Path::new(path);
    let read = fs::read_dir(p).map_err(|e| FileEngineError::from_io_path(e, path))?;

    let mut entries = Vec::new();
    for item in read {
        let entry = match item {
            Ok(e) => e,
            Err(e) => return Err(FileEngineError::from_io_path(e, path)),
        };
        let entry_path = entry.path();
        match FileEntry::from_path(&entry_path) {
            Ok(entry) => {
                if include_hidden || !entry.is_hidden {
                    entries.push(entry);
                }
            }
            // Race: entry vanished between read_dir and stat.
            Err(FileEngineError::NotFound(_)) => continue,
            Err(other) => return Err(other),
        }
    }
    sort_entries(&mut entries, order);
    Ok(entries)
}

/// Stat a single path without following symlinks beyond the link itself.
pub fn stat_path(path: &str) -> FileEngineResult<FileEntry> {
    FileEntry::from_path(path)
}

/// Return `true` when `path` exists (any kind, including dangling symlinks
/// reported by the OS as present).
pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}
