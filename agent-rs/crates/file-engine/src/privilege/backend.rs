//! Backend abstraction shared by the local filesystem and elevated channels.
//!
//! The assembly layer picks a backend per path: local access for ordinary
//! paths, the Root backend or Shizuku backend when the path is restricted.

use async_trait::async_trait;

use crate::error::FileEngineResult;
use crate::fs_ops::{FileEntry, TaskHandle};

/// Filesystem operations that behave the same on the local host and over an
/// elevated channel.
#[async_trait]
pub trait FsBackend: Send + Sync {
    /// List a directory.
    async fn list_dir(&self, path: &str) -> FileEngineResult<Vec<FileEntry>>;
    /// Stat a single path.
    async fn stat(&self, path: &str) -> FileEngineResult<FileEntry>;
    /// Check existence.
    async fn exists(&self, path: &str) -> FileEngineResult<bool>;
    /// Create a directory tree.
    async fn mkdir(&self, path: &str) -> FileEngineResult<()>;
    /// Remove a file or directory tree.
    async fn remove(&self, path: &str) -> FileEngineResult<()>;
    /// Copy a file or tree to `dest` (best-effort preserve metadata).
    async fn copy(&self, src: &str, dest: &str) -> FileEngineResult<()>;
    /// Set permission bits.
    async fn chmod(&self, path: &str, mode: u32) -> FileEngineResult<()>;
    /// Set owner / group (only works on an elevated backend).
    async fn chown(&self, path: &str, uid: u32, gid: u32) -> FileEngineResult<()>;
    /// Read a whole regular file into memory.
    async fn read_file(&self, path: &str) -> FileEngineResult<Vec<u8>>;
}

/// Local filesystem backend (standard user privileges).
pub struct LocalBackend;

#[async_trait]
impl FsBackend for LocalBackend {
    async fn list_dir(&self, path: &str) -> FileEngineResult<Vec<FileEntry>> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || {
            crate::fs_ops::list_dir(&path, crate::fs_ops::SortOrder::NameAsc, true)
        })
        .await
        .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn stat(&self, path: &str) -> FileEngineResult<FileEntry> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || crate::fs_ops::stat_path(&path))
            .await
            .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn exists(&self, path: &str) -> FileEngineResult<bool> {
        let path = path.to_string();
        Ok(
            tokio::task::spawn_blocking(move || crate::fs_ops::exists(&path))
                .await
                .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?,
        )
    }

    async fn mkdir(&self, path: &str) -> FileEngineResult<()> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || crate::fs_ops::new_dir(&path))
            .await
            .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn remove(&self, path: &str) -> FileEngineResult<()> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || {
            crate::fs_ops::remove_tree_permanent(std::path::Path::new(&path))
        })
        .await
        .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn copy(&self, src: &str, dest: &str) -> FileEngineResult<()> {
        let src = src.to_string();
        let dest = dest.to_string();
        tokio::task::spawn_blocking(move || {
            crate::fs_ops::copy_path(
                &src,
                &dest,
                crate::fs_ops::ConflictPolicy::Overwrite,
                &TaskHandle::new(),
                |_| {},
                |_| Err(crate::error::FileEngineError::Cancelled),
            )
            .map(|_| ())
        })
        .await
        .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn chmod(&self, path: &str, mode: u32) -> FileEngineResult<()> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || crate::fs_ops::chmod(&path, mode))
            .await
            .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn chown(&self, path: &str, uid: u32, gid: u32) -> FileEngineResult<()> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || crate::fs_ops::chown(&path, uid, gid))
            .await
            .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }

    async fn read_file(&self, path: &str) -> FileEngineResult<Vec<u8>> {
        let path = path.to_string();
        tokio::task::spawn_blocking(move || {
            std::fs::read(&path).map_err(|e| crate::error::FileEngineError::from_io_path(e, &path))
        })
        .await
        .map_err(|e| crate::error::FileEngineError::ChannelClosed(e.to_string()))?
    }
}
