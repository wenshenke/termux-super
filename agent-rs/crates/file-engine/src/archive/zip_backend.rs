//! Pure-Rust ZIP backend (browse, random-access read, extract selected entries).

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use encoding_rs::GB18030;
use zip::ZipArchive;

use super::entry::ArchiveEntry;
use crate::error::{FileEngineError, FileEngineResult};

/// Decode a raw ZIP entry name: strict UTF-8 first, GB18030 fallback.
fn decode_zip_name(raw: &[u8]) -> String {
    if std::str::from_utf8(raw).is_ok() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    let (dec, _, _) = GB18030.decode(raw);
    dec.into_owned()
}

fn zip_date_to_unix(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> u64 {
    // Best-effort epoch seconds; year out of range yields 0.
    let year = year as i32;
    if !(1970..=2100).contains(&year) {
        return 0;
    }
    let month = month as i32;
    let day = day as i32;
    let days_in_month = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut days: i64 = 0;
    for y in 1970..year {
        days += if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
            366
        } else {
            365
        };
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    for m in 1..month {
        let mut d = days_in_month[(m - 1) as usize];
        if m == 2 && leap {
            d = 29;
        }
        days += d;
    }
    days += (day - 1) as i64;
    let secs = days * 86400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64;
    secs.max(0) as u64
}

/// ZIP archive opened from a local file.
pub struct ZipBackend {
    archive: RefCell<ZipArchive<File>>,
    entries: Vec<ArchiveEntry>,
}

impl ZipBackend {
    /// Open a ZIP file on disk.
    pub fn open(path: &str) -> FileEngineResult<Self> {
        let file = File::open(path).map_err(|e| FileEngineError::from_io_path(e, path))?;
        let mut archive = ZipArchive::new(file)
            .map_err(|e| FileEngineError::Archive(format!("打开 ZIP 失败: {e}")))?;
        let mut entries = Vec::with_capacity(archive.len());
        for i in 0..archive.len() {
            let f = archive
                .by_index(i)
                .map_err(|e| FileEngineError::Archive(format!("读取 ZIP 条目失败: {e}")))?;
            let name = decode_zip_name(f.name_raw());
            let mtime = f.last_modified().map(|d| {
                zip_date_to_unix(
                    d.year(),
                    d.month(),
                    d.day(),
                    d.hour(),
                    d.minute(),
                    d.second(),
                )
            });
            entries.push(ArchiveEntry {
                path: normalise_path(&name),
                is_dir: f.is_dir(),
                size: f.size(),
                compressed_size: Some(f.compressed_size()),
                mtime,
                symlink: if f.is_symlink() {
                    Some(f.name().to_string())
                } else {
                    None
                },
            });
        }
        Ok(Self {
            archive: RefCell::new(archive),
            entries,
        })
    }

    /// Snapshot of all entries.
    pub fn entries(&self) -> &[ArchiveEntry] {
        &self.entries
    }

    /// Read one inner entry fully into memory.
    pub fn read_entry(&self, inner_path: &str) -> FileEngineResult<Vec<u8>> {
        let index = self
            .entries
            .iter()
            .position(|e| e.path == inner_path)
            .ok_or_else(|| FileEngineError::not_found(inner_path))?;
        let mut archive = self.archive.borrow_mut();
        let mut f = archive
            .by_index(index)
            .map_err(|e| FileEngineError::Archive(format!("读取 ZIP 条目失败: {e}")))?;
        if f.is_dir() {
            return Err(FileEngineError::InvalidArgument(format!(
                "{inner_path} 是目录"
            )));
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)
            .map_err(|e| FileEngineError::Archive(e.to_string()))?;
        Ok(buf)
    }

    /// Extract the selected inner entries to `dest`. Directories are created as
    /// needed; entries outside `dest` (zip-slip) are rejected.
    pub fn extract_entries(&self, paths: &[String], dest: &str) -> FileEngineResult<()> {
        let dest_dir = Path::new(dest);
        fs::create_dir_all(dest_dir).map_err(|e| FileEngineError::from_io_path(e, dest))?;
        let mut archive = self.archive.borrow_mut();

        for wanted in paths {
            let Some(index) = self.entries.iter().position(|e| &e.path == wanted) else {
                continue;
            };
            let mut f = archive
                .by_index(index)
                .map_err(|e| FileEngineError::Archive(format!("读取 ZIP 条目失败: {e}")))?;
            if f.is_dir() {
                continue;
            }
            let safe = f
                .enclosed_name()
                .ok_or_else(|| FileEngineError::Archive(format!("非法 ZIP 路径: {wanted}")))?;
            let target = dest_dir.join(safe);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
            }
            let mut out = File::create(&target)
                .map_err(|e| FileEngineError::from_io_path(e, &target.to_string_lossy()))?;
            std::io::copy(&mut f, &mut out).map_err(|e| FileEngineError::Archive(e.to_string()))?;
        }
        Ok(())
    }
}

fn normalise_path(name: &str) -> String {
    name.replace('\\', "/")
}
