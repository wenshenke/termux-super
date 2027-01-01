//! Pure-Rust 7z backend (sevenz-rust): browse and extract.
//!
//! Solid archives are decoded sequentially; a fresh reader is opened per
//! random-access read. Encrypted entries / split volumes are delegated to the
//! CLI backend by the dispatcher when the pure Rust path fails.

use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use sevenz_rust::{Password, SevenZReader};

use super::entry::ArchiveEntry;
use crate::error::{FileEngineError, FileEngineResult};

/// 7z archive backend.
pub struct SevenZBackend {
    source_path: String,
    entries: Vec<ArchiveEntry>,
}

impl SevenZBackend {
    /// Open a 7z archive on disk.
    pub fn open(path: &str) -> FileEngineResult<Self> {
        let reader = SevenZReader::open(path, Password::empty())
            .map_err(|e| FileEngineError::Archive(format!("打开 7z 失败: {e}")))?;
        let entries: Vec<ArchiveEntry> = reader
            .archive()
            .files
            .iter()
            .map(|e| ArchiveEntry {
                path: normalise(e.name()),
                is_dir: e.is_directory(),
                size: e.size(),
                compressed_size: None,
                mtime: None,
                symlink: None,
            })
            .collect();
        Ok(Self {
            source_path: path.to_string(),
            entries,
        })
    }

    /// Snapshot of all entries.
    pub fn entries(&self) -> &[ArchiveEntry] {
        &self.entries
    }

    /// Read one inner entry fully into memory.
    pub fn read_entry(&self, inner_path: &str) -> FileEngineResult<Vec<u8>> {
        let mut reader = SevenZReader::open(&self.source_path, Password::empty())
            .map_err(|e| FileEngineError::Archive(format!("重新打开 7z 失败: {e}")))?;
        let mut found: Option<Vec<u8>> = None;
        let wanted = inner_path.to_string();
        reader
            .for_each_entries(|entry, stream| {
                if normalise(entry.name()) == wanted {
                    let mut buf = Vec::with_capacity(entry.size() as usize);
                    stream.read_to_end(&mut buf).map_err(sevenz_err)?;
                    found = Some(buf);
                    return Ok(false);
                }
                Ok(true)
            })
            .map_err(|e| FileEngineError::Archive(format!("读取 7z 条目失败: {e}")))?;
        found.ok_or_else(|| FileEngineError::not_found(inner_path))
    }

    /// Extract the selected entries to `dest`.
    pub fn extract_entries(&self, paths: &[String], dest: &str) -> FileEngineResult<()> {
        let dest_dir = Path::new(dest);
        fs::create_dir_all(dest_dir).map_err(|e| FileEngineError::from_io_path(e, dest))?;
        let mut reader = SevenZReader::open(&self.source_path, Password::empty())
            .map_err(|e| FileEngineError::Archive(format!("重新打开 7z 失败: {e}")))?;
        let wanted: HashSet<&str> = paths.iter().map(|s| s.as_str()).collect();

        reader
            .for_each_entries(|entry, stream| {
                let name = normalise(entry.name());
                if entry.is_directory() || !wanted.contains(name.as_str()) {
                    return Ok(true);
                }
                let target = dest_dir.join(safe_join(&name));
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(sevenz_err)?;
                }
                let mut out = File::create(&target).map_err(sevenz_err)?;
                std::io::copy(stream, &mut out).map_err(sevenz_err)?;
                Ok(true)
            })
            .map_err(|e| FileEngineError::Archive(format!("解压 7z 失败: {e}")))?;
        Ok(())
    }
}

fn sevenz_err(e: std::io::Error) -> sevenz_rust::Error {
    sevenz_rust::Error::io(e)
}

/// Normalise separators for display / matching.
fn normalise(name: &str) -> String {
    name.replace('\\', "/")
}

/// Join an inner entry path onto the destination, rejecting absolute paths and
/// `..` segments (zip-slip protection).
fn safe_join(name: &str) -> PathBuf {
    let p = Path::new(name);
    if p.is_absolute() || p.components().any(|c| c.as_os_str() == "..") {
        return PathBuf::from(Path::new(name).file_name().unwrap_or_default());
    }
    p.to_path_buf()
}
