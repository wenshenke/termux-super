//! Pure-Rust tar family backend: plain tar and tar.gz (flate2).
//!
//! tar.bz2 / tar.xz / tar.zst are delegated to the CLI backend by the
//! dispatcher; this module keeps the common tar reading path shared.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use tar::Archive;

use super::entry::{ArchiveEntry, ArchiveFormat};
use crate::error::{FileEngineError, FileEngineResult};

fn collect_entries<R: Read>(archive: &mut Archive<R>) -> Vec<ArchiveEntry> {
    let mut out = Vec::new();
    if let Ok(entries) = archive.entries() {
        for e in entries.flatten() {
            let header = e.header();
            let path = e
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mtime = header.mtime().ok();
            let symlink = if header.entry_type().is_symlink() {
                header
                    .link_name()
                    .ok()
                    .flatten()
                    .map(|l| l.to_string_lossy().into_owned())
            } else {
                None
            };
            out.push(ArchiveEntry {
                path: path.replace('\\', "/"),
                is_dir: header.entry_type().is_dir(),
                size: e.size(),
                compressed_size: None,
                mtime,
                symlink,
            });
        }
    }
    out
}

/// tar / tar.gz archive backend.
pub struct TarBackend {
    source_path: String,
    gzipped: bool,
    entries: Vec<ArchiveEntry>,
}

impl TarBackend {
    /// Open a tar-family archive. `format` must be `Tar` or `TarGz`.
    pub fn open(path: &str, format: ArchiveFormat) -> FileEngineResult<Self> {
        let gzipped = matches!(format, ArchiveFormat::TarGz);
        let file = File::open(path).map_err(|e| FileEngineError::from_io_path(e, path))?;
        let mut entries = if gzipped {
            let mut archive = Archive::new(GzDecoder::new(file));
            collect_entries(&mut archive)
        } else {
            let mut archive = Archive::new(file);
            collect_entries(&mut archive)
        };
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Self {
            source_path: path.to_string(),
            gzipped,
            entries,
        })
    }

    /// Snapshot of all entries.
    pub fn entries(&self) -> &[ArchiveEntry] {
        &self.entries
    }

    /// Read one inner entry fully into memory.
    pub fn read_entry(&self, inner_path: &str) -> FileEngineResult<Vec<u8>> {
        let file = File::open(&self.source_path)
            .map_err(|e| FileEngineError::from_io_path(e, &self.source_path))?;
        let mut archive: Archive<Box<dyn Read + Send>> = if self.gzipped {
            Archive::new(Box::new(GzDecoder::new(file)))
        } else {
            Archive::new(Box::new(file))
        };
        let mut found: Option<Vec<u8>> = None;
        for e in archive
            .entries()
            .map_err(|e| FileEngineError::Archive(e.to_string()))?
        {
            let mut e = e.map_err(|er| FileEngineError::Archive(er.to_string()))?;
            let p = e
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            if p.replace('\\', "/") == inner_path {
                let mut buf = Vec::with_capacity(e.size() as usize);
                e.read_to_end(&mut buf)
                    .map_err(|er| FileEngineError::Archive(er.to_string()))?;
                found = Some(buf);
                break;
            }
        }
        found.ok_or_else(|| FileEngineError::not_found(inner_path))
    }

    /// Extract the selected entries to `dest`.
    pub fn extract_entries(&self, paths: &[String], dest: &str) -> FileEngineResult<()> {
        let dest_dir = Path::new(dest);
        fs::create_dir_all(dest_dir).map_err(|e| FileEngineError::from_io_path(e, dest))?;
        let file = File::open(&self.source_path)
            .map_err(|e| FileEngineError::from_io_path(e, &self.source_path))?;
        let mut archive: Archive<Box<dyn Read + Send>> = if self.gzipped {
            Archive::new(Box::new(GzDecoder::new(file)))
        } else {
            Archive::new(Box::new(file))
        };
        let wanted: HashSet<&str> = paths.iter().map(|s| s.as_str()).collect();

        for e in archive
            .entries()
            .map_err(|e| FileEngineError::Archive(e.to_string()))?
        {
            let mut e = e.map_err(|er| FileEngineError::Archive(er.to_string()))?;
            let p = e
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let p = p.replace('\\', "/");
            if e.header().entry_type().is_dir() || !wanted.contains(p.as_str()) {
                continue;
            }
            let target = dest_dir.join(safe_join(&p));
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|er| FileEngineError::from_io_path(er, &parent.to_string_lossy()))?;
            }
            let mut out = File::create(&target)
                .map_err(|er| FileEngineError::from_io_path(er, &target.to_string_lossy()))?;
            std::io::copy(&mut e, &mut out)
                .map_err(|er| FileEngineError::Archive(er.to_string()))?;
        }
        Ok(())
    }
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
