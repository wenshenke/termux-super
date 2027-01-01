//! Per-file asynchronous mutation queue (Pi `withFileMutationQueue`).

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use dashmap::DashMap;
use tokio::sync::Mutex;

/// Serializes read-modify-write sequences on the same canonical file path
/// while leaving different paths fully concurrent.
#[derive(Clone, Default)]
pub struct FileMutationQueue {
    locks: Arc<DashMap<PathBuf, Arc<Mutex<()>>>>,
}

impl FileMutationQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalize `path` into a stable lock key: absolutize against the current
    /// dir, resolve `.` / `..` lexically (no filesystem access, so it also
    /// works for files that do not exist yet).
    pub fn lock_key(path: &Path) -> PathBuf {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("/"))
                .join(path)
        };
        let mut normalized = PathBuf::new();
        for comp in absolute.components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                other => normalized.push(other.as_os_str()),
            }
        }
        normalized
    }

    fn lock_for(&self, key: &Path) -> Arc<Mutex<()>> {
        self.locks
            .entry(key.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Run `f` while holding the exclusive lock for `path`.
    pub async fn with_lock<F, Fut, T>(&self, path: &Path, f: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let key = Self::lock_key(path);
        let lock = self.lock_for(&key);
        let guard = lock.lock().await;
        let out = f().await;
        drop(guard);
        out
    }

    /// Number of live per-path locks (for tests / diagnostics).
    pub fn tracked_paths(&self) -> usize {
        self.locks.len()
    }
}

impl std::fmt::Debug for FileMutationQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileMutationQueue")
            .field("tracked_paths", &self.locks.len())
            .finish()
    }
}
