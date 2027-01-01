//! Random-access HEX viewer/editor.
//!
//! The whole file is never loaded into memory: pages are read on demand, and
//! in-memory modifications are stored in an offset map until saved.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};

use crate::error::{FileEngineError, FileEngineResult};

/// One visible page of bytes plus its ASCII rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexPage {
    /// Absolute offset of the first byte.
    pub offset: u64,
    /// Bytes in the page (modifications already applied).
    pub bytes: Vec<u8>,
    /// Best-effort printable ASCII representation.
    pub ascii: String,
}

/// Byte search pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchPattern {
    /// Plain UTF-8 text.
    Text(String),
    /// Hex bytes; `None` entries are wildcards (`??`).
    Bytes(Vec<Option<u8>>),
}

/// Open a file for random-access HEX access.
pub struct HexFile {
    path: String,
    size: u64,
    modifications: BTreeMap<u64, u8>,
    dirty: bool,
}

impl HexFile {
    /// Open a file (metadata only; contents are read lazily).
    pub fn open(path: &str) -> FileEngineResult<Self> {
        let meta = fs::metadata(path).map_err(|e| FileEngineError::from_io_path(e, path))?;
        Ok(Self {
            path: path.to_string(),
            size: meta.len(),
            modifications: BTreeMap::new(),
            dirty: false,
        })
    }

    /// File size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Whether the buffer has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Number of modified bytes.
    pub fn modified_bytes(&self) -> usize {
        self.modifications.len()
    }

    /// Read `len` bytes starting at `offset`, applying pending modifications.
    pub fn read_page(&self, offset: u64, len: usize) -> FileEngineResult<HexPage> {
        let start = offset.min(self.size);
        let end = (start + len as u64).min(self.size);
        let len = (end - start) as usize;
        let mut buf = vec![0u8; len];
        if len > 0 {
            let mut file =
                File::open(&self.path).map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
            file.seek(SeekFrom::Start(start))
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
            file.read_exact(&mut buf)
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        }
        for (idx, b) in buf.iter_mut().enumerate() {
            let off = start + idx as u64;
            if let Some(val) = self.modifications.get(&off) {
                *b = *val;
            }
        }
        let ascii = buf.iter().map(|b| ascii_char(*b)).collect();
        Ok(HexPage {
            offset: start,
            bytes: buf,
            ascii,
        })
    }

    /// Apply a single byte modification in memory.
    pub fn patch(&mut self, offset: u64, value: u8) -> FileEngineResult<()> {
        if offset >= self.size {
            return Err(FileEngineError::InvalidArgument(format!(
                "offset {offset} is past end of file (size {})",
                self.size
            )));
        }
        self.modifications.insert(offset, value);
        self.dirty = true;
        Ok(())
    }

    /// Apply a range of bytes starting at `offset`.
    pub fn patch_range(&mut self, offset: u64, data: &[u8]) -> FileEngineResult<()> {
        for (i, b) in data.iter().enumerate() {
            self.patch(offset + i as u64, *b)?;
        }
        Ok(())
    }

    /// Search the whole file for the pattern. Returns matching offsets.
    pub fn search(&self, pattern: &SearchPattern) -> FileEngineResult<Vec<u64>> {
        let needle: Vec<Option<u8>> = match pattern {
            SearchPattern::Text(text) => text.as_bytes().iter().map(|b| Some(*b)).collect(),
            SearchPattern::Bytes(bytes) => bytes.clone(),
        };
        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let mut file =
            File::open(&self.path).map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        let chunk = 64 * 1024;
        let mut buf = vec![0u8; chunk];
        let mut prev: Vec<u8> = Vec::new();
        let mut offsets = Vec::new();
        let mut base: u64 = 0;

        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
            if n == 0 {
                break;
            }
            let mut window = Vec::with_capacity(prev.len() + n);
            window.extend_from_slice(&prev);
            window.extend_from_slice(&buf[..n]);

            let start_search = prev.len();
            for i in start_search..=window.len().saturating_sub(needle.len()) {
                if matches_wildcard(&window[i..], &needle) {
                    let off = base + (i - prev.len()) as u64;
                    if off < self.size {
                        offsets.push(off);
                    }
                }
            }
            prev = window
                .iter()
                .rev()
                .take(needle.len().saturating_sub(1))
                .copied()
                .collect::<Vec<_>>();
            prev.reverse();
            base += n as u64;
        }
        Ok(offsets)
    }

    /// Write all in-memory modifications back to the original file.
    pub fn save(&mut self) -> FileEngineResult<()> {
        if self.modifications.is_empty() {
            return Ok(());
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        for (offset, value) in &self.modifications {
            file.seek(SeekFrom::Start(*offset))
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
            file.write_all(&[*value])
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        }
        file.flush()
            .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        self.dirty = false;
        Ok(())
    }

    /// Save the modified content to a new file, leaving the original untouched.
    pub fn save_as(&self, dest: &str) -> FileEngineResult<()> {
        let mut src =
            File::open(&self.path).map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
        let mut out = File::create(dest).map_err(|e| FileEngineError::from_io_path(e, dest))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut offset = 0u64;
        loop {
            let n = src
                .read(&mut buf)
                .map_err(|e| FileEngineError::from_io_path(e, &self.path))?;
            if n == 0 {
                break;
            }
            for (i, b) in buf[..n].iter_mut().enumerate() {
                if let Some(val) = self.modifications.get(&(offset + i as u64)) {
                    *b = *val;
                }
            }
            out.write_all(&buf[..n])
                .map_err(|e| FileEngineError::from_io_path(e, dest))?;
            offset += n as u64;
        }
        Ok(())
    }
}

fn ascii_char(b: u8) -> char {
    if (32..=126).contains(&b) {
        b as char
    } else {
        '.'
    }
}

fn matches_wildcard(window: &[u8], needle: &[Option<u8>]) -> bool {
    if window.len() < needle.len() {
        return false;
    }
    needle
        .iter()
        .zip(&window[..needle.len()])
        .all(|(n, b)| match n {
            Some(v) => v == b,
            None => true,
        })
}

/// Parse a byte offset: decimal, or `0x`-prefixed hexadecimal.
pub fn parse_offset(input: &str) -> FileEngineResult<u64> {
    let s = input.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|e| FileEngineError::InvalidArgument(e.to_string()))
    } else {
        s.parse::<u64>()
            .map_err(|e| FileEngineError::InvalidArgument(e.to_string()))
    }
}

/// Parse a hex byte pattern: whitespace-separated bytes, `??` is a wildcard.
pub fn parse_hex_pattern(input: &str) -> FileEngineResult<Vec<Option<u8>>> {
    let mut out = Vec::new();
    for token in input.split_whitespace() {
        if token == "??" {
            out.push(None);
        } else {
            let v = u8::from_str_radix(token, 16)
                .map_err(|e| FileEngineError::InvalidArgument(e.to_string()))?;
            out.push(Some(v));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn page_reads_and_patches() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bin");
        let mut f = File::create(&path).unwrap();
        f.write_all(b"abcdefgh").unwrap();
        drop(f);

        let mut hex = HexFile::open(path.to_str().unwrap()).unwrap();
        hex.patch(2, b'X').unwrap();
        let page = hex.read_page(0, 8).unwrap();
        assert_eq!(page.bytes, b"abXdefgh");
        assert_eq!(hex.modified_bytes(), 1);
        assert!(hex.is_dirty());
    }

    #[test]
    fn search_wildcard() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bin");
        let mut f = File::create(&path).unwrap();
        f.write_all(&[0x89, 0x50, 0x4E, 0x47, 0x0D]).unwrap();
        drop(f);
        let hex = HexFile::open(path.to_str().unwrap()).unwrap();
        let pat = parse_hex_pattern("89 50 4E 47 ??").unwrap();
        let hits = hex.search(&SearchPattern::Bytes(pat)).unwrap();
        assert_eq!(hits, vec![0]);
    }

    #[test]
    fn parse_offset_decimal_and_hex() {
        assert_eq!(parse_offset("42").unwrap(), 42);
        assert_eq!(parse_offset("0x2A").unwrap(), 42);
        assert!(parse_offset("0xZZ").is_err());
    }
}
