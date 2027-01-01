//! Human-UI trash can: deleted files are moved to a hidden `.AgentTrash/`
//! directory on the same filesystem (fast `rename`), with a sidecar manifest so
//! they can be restored. Cross-partition deletion falls back to copy + delete.
//!
//! **Scope note (design 8.4):** this is only used by the file manager UI. The
//! Agent's own `bash` shell is never intercepted or rewritten — `rm` keeps
//! its original semantics.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{FileEngineError, FileEngineResult};
use crate::fs_ops::task::TaskHandle;

use super::copy::{remove_tree_permanent, same_fs_root};

/// One entry visible in the trash list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashEntry {
    /// Trash entry id (directory name inside the trash root).
    pub id: String,
    /// Original file / directory name.
    pub name: String,
    /// Original absolute path.
    pub original_path: String,
    /// When trashed, unix epoch seconds.
    pub trashed_at: u64,
    /// Stored size in bytes.
    pub size: u64,
    /// Whether the original was a directory.
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TrashMeta {
    original_path: String,
    original_name: String,
    trashed_at: u64,
    is_dir: bool,
}

/// Report of a trash / permanent-delete run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashReport {
    pub trashed: u64,
    pub permanently_deleted: u64,
    pub missing: u64,
}

/// Locate the trash root for a source path.
///
/// Prefers `.AgentTrash/` on the same filesystem as the source; falls back to
/// `$PREFIX/tmp/fm-trash/` (or the OS temp dir) when that directory is not
/// creatable / writable.
pub fn trash_root_for(src_path: &str) -> PathBuf {
    let primary = same_fs_root(Path::new(src_path)).join(".AgentTrash");
    if ensure_writable(&primary) {
        return primary;
    }

    let fallback = match std::env::var("PREFIX") {
        Ok(prefix) => PathBuf::from(prefix).join("tmp").join("fm-trash"),
        Err(_) => std::env::temp_dir().join("fm-trash"),
    };
    let _ = fs::create_dir_all(&fallback);
    fallback
}

fn ensure_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".fm-write-probe");
    match fs::write(&probe, b"x") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn current_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Move `paths` into the trash.
///
/// Missing entries are counted as `missing` rather than aborting the batch.
pub fn trash_paths(paths: &[String], handle: &TaskHandle) -> FileEngineResult<TrashReport> {
    let mut report = TrashReport::default();
    for path in paths {
        if handle.is_cancelled() {
            return Err(FileEngineError::Cancelled);
        }
        let p = Path::new(path);
        if !p.exists() {
            report.missing += 1;
            continue;
        }

        let trash_root = trash_root_for(path);
        fs::create_dir_all(&trash_root)
            .map_err(|e| FileEngineError::from_io_path(e, &trash_root.to_string_lossy()))?;

        let meta = fs::symlink_metadata(p).map_err(|e| FileEngineError::from_io_path(e, path))?;
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let id = Uuid::new_v4().simple().to_string();
        let entry_dir = trash_root.join(&id);
        let stored = entry_dir.join(&name);
        fs::create_dir_all(&entry_dir)
            .map_err(|e| FileEngineError::from_io_path(e, &entry_dir.to_string_lossy()))?;

        // Same-filesystem rename (fast path); copy+delete fallback otherwise.
        match fs::rename(p, &stored) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                super::copy::copy_path(
                    path,
                    &stored.to_string_lossy(),
                    super::copy::ConflictPolicy::Overwrite,
                    handle,
                    |_| {},
                    |_| Err(FileEngineError::Cancelled),
                )?;
                remove_tree_permanent(p)?;
            }
            Err(e) => return Err(FileEngineError::from_io_path(e, &stored.to_string_lossy())),
        }

        let meta_json = TrashMeta {
            original_path: path.clone(),
            original_name: name,
            trashed_at: current_unix(),
            is_dir: meta.is_dir(),
        };
        let meta_bytes =
            serde_json::to_vec(&meta_json).map_err(|e| FileEngineError::Encoding(e.to_string()))?;
        fs::write(entry_dir.join("meta.json"), meta_bytes)
            .map_err(|e| FileEngineError::from_io_path(e, &entry_dir.to_string_lossy()))?;

        report.trashed += 1;
    }
    Ok(report)
}

/// List all entries in every known trash root.
pub fn list_trash() -> FileEngineResult<Vec<TrashEntry>> {
    let roots = known_trash_roots();
    let mut out = Vec::new();
    for root in roots {
        let dir = match fs::read_dir(&root) {
            Ok(d) => d,
            Err(_) => continue,
        };
        for entry in dir {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            let meta_path = entry.path().join("meta.json");
            let meta: TrashMeta = match fs::read_to_string(&meta_path) {
                Ok(s) => match serde_json::from_str(&s) {
                    Ok(m) => m,
                    Err(_) => continue,
                },
                Err(_) => continue,
            };
            let stored = entry
                .path()
                .join(&meta.original_name)
                .canonicalize()
                .unwrap_or_else(|_| entry.path().join(&meta.original_name));
            let size = fs::symlink_metadata(&stored).map(|m| m.len()).unwrap_or(0);
            out.push(TrashEntry {
                id: entry.file_name().to_string_lossy().into_owned(),
                name: meta.original_name,
                original_path: meta.original_path,
                trashed_at: meta.trashed_at,
                size,
                is_dir: meta.is_dir,
            });
        }
    }
    Ok(out)
}

/// Restore a trashed entry back to its original path.
///
/// Fails with [`FileEngineError::AlreadyExists`] when the original path is
/// occupied again.
pub fn restore(entry_id: &str) -> FileEngineResult<String> {
    let root = locate_entry(entry_id)?;
    let entry_dir = root.join(entry_id);
    let meta_path = entry_dir.join("meta.json");
    let meta: TrashMeta = fs::read_to_string(&meta_path)
        .map_err(|e| FileEngineError::from_io_path(e, &meta_path.to_string_lossy()))
        .and_then(|s| {
            serde_json::from_str(&s).map_err(|e| FileEngineError::Encoding(e.to_string()))
        })?;

    let stored = entry_dir.join(&meta.original_name);
    let target = PathBuf::from(&meta.original_path);
    if target.exists() {
        return Err(FileEngineError::AlreadyExists(meta.original_path));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
    }
    match fs::rename(&stored, &target) {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            super::copy::copy_path(
                &stored.to_string_lossy(),
                &target.to_string_lossy(),
                super::copy::ConflictPolicy::Overwrite,
                &TaskHandle::new(),
                |_| {},
                |_| Err(FileEngineError::Cancelled),
            )?;
            remove_tree_permanent(&stored)?;
        }
        Err(e) => return Err(FileEngineError::from_io_path(e, &target.to_string_lossy())),
    }
    let _ = fs::remove_dir(&entry_dir);
    Ok(meta.original_path)
}

/// Permanently delete the given trashed entries.
pub fn permanent_delete_trash(ids: &[String]) -> FileEngineResult<TrashReport> {
    let mut report = TrashReport::default();
    for id in ids {
        let root = match locate_entry(id) {
            Ok(r) => r,
            Err(_) => {
                report.missing += 1;
                continue;
            }
        };
        let entry_dir = root.join(id);
        remove_tree_permanent(&entry_dir)?;
        report.permanently_deleted += 1;
    }
    Ok(report)
}

/// Permanently delete filesystem paths directly (bypassing the trash).
pub fn permanent_delete(paths: &[String], handle: &TaskHandle) -> FileEngineResult<TrashReport> {
    let mut report = TrashReport::default();
    for path in paths {
        if handle.is_cancelled() {
            return Err(FileEngineError::Cancelled);
        }
        let p = Path::new(path);
        if !p.exists() {
            report.missing += 1;
            continue;
        }
        remove_tree_permanent(p)?;
        report.permanently_deleted += 1;
    }
    Ok(report)
}

/// Empty every known trash root.
pub fn clear_trash() -> FileEngineResult<u64> {
    let mut count = 0;
    for root in known_trash_roots() {
        let dir = match fs::read_dir(&root) {
            Ok(d) => d,
            Err(_) => continue,
        };
        for entry in dir {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            remove_tree_permanent(&entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}

fn known_trash_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let local = PathBuf::from("/").join(".AgentTrash");
    roots.push(local);
    if let Ok(prefix) = std::env::var("PREFIX") {
        roots.push(PathBuf::from(prefix).join("tmp").join("fm-trash"));
    }
    roots.push(std::env::temp_dir().join("fm-trash"));
    roots
}

fn locate_entry(entry_id: &str) -> FileEngineResult<PathBuf> {
    for root in known_trash_roots() {
        if root.join(entry_id).is_dir() {
            return Ok(root);
        }
    }
    Err(FileEngineError::not_found(format!(
        "trash entry {entry_id}"
    )))
}
