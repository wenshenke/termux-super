//! Recursive directory size computation, cancellable with progress reporting.

use walkdir::WalkDir;

use crate::error::FileEngineError;
use crate::fs_ops::task::TaskHandle;

/// Aggregated size report for a directory tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SizeReport {
    /// Total regular file bytes in the tree.
    pub bytes: u64,
    /// Number of regular files.
    pub files: u64,
    /// Number of directories (excluding the root itself).
    pub dirs: u64,
}

/// Recursively walk `path` and sum file sizes.
///
/// Symlinks are never followed. `on_progress` is invoked with the current
/// entry path and accumulated byte count so the UI can show "calculating…".
/// The task is aborted when `handle` reports cancellation.
pub fn dir_size<F>(
    path: &str,
    handle: &TaskHandle,
    mut on_progress: F,
) -> crate::error::FileEngineResult<SizeReport>
where
    F: FnMut(&str, u64),
{
    let mut report = SizeReport::default();

    for entry in WalkDir::new(path).follow_links(false) {
        if handle.is_cancelled() {
            return Err(FileEngineError::Cancelled);
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                // Skip inaccessible sub-directories instead of failing the whole scan.
                tracing::debug!("dir_size: skip inaccessible entry: {e}");
                continue;
            }
        };

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        if entry.file_type().is_dir() {
            report.dirs += 1;
        } else {
            report.files += 1;
            report.bytes += meta.len();
        }
        on_progress(entry.path().to_string_lossy().as_ref(), report.bytes);
    }

    Ok(report)
}
