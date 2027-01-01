//! Line offset index for large-file paged reading.
//!
//! The index stores the byte offset of every line start. It can be built once
//! from a byte slice or streamed from a reader; the editor then locates any
//! line in O(1) and reads only the requested page, keeping memory usage flat.

use std::io::{Read, Seek, SeekFrom};

use crate::error::{FileEngineError, FileEngineResult};

/// Line offset index of a text file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineIndex {
    offsets: Vec<u64>,
    file_size: u64,
}

impl LineIndex {
    /// Build the index from an in-memory byte slice.
    pub fn build_from_bytes(data: &[u8]) -> Self {
        let mut offsets = vec![0u64];
        for (pos, byte) in data.iter().enumerate() {
            if *byte == b'\n' {
                offsets.push(pos as u64 + 1);
            }
        }
        Self {
            offsets,
            file_size: data.len() as u64,
        }
    }

    /// Stream the index from a reader without holding the whole file.
    pub fn build<R: Read>(reader: &mut R) -> FileEngineResult<Self> {
        let mut offsets = vec![0u64];
        let mut buf = [0u8; 64 * 1024];
        let mut pos: u64 = 0;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| FileEngineError::Encoding(e.to_string()))?;
            if n == 0 {
                break;
            }
            for byte in &buf[..n] {
                if *byte == b'\n' {
                    offsets.push(pos + 1);
                }
                pos += 1;
            }
        }
        Ok(Self {
            offsets,
            file_size: pos,
        })
    }

    /// Total number of lines. A trailing newline does not create an extra
    /// empty final line.
    pub fn total_lines(&self) -> u64 {
        let n = self.offsets.len() as u64;
        if n > 1 && self.offsets.last() == Some(&self.file_size) {
            n - 1
        } else {
            n
        }
    }

    /// Total file size in bytes.
    pub fn file_size(&self) -> u64 {
        self.file_size
    }

    /// Byte offset of line `index` (0-based).
    pub fn line_offset(&self, index: u64) -> Option<u64> {
        self.offsets.get(index as usize).copied()
    }

    /// Read up to `count` lines starting at `start_line` (0-based) from `file`.
    ///
    /// Lines longer than `max_line_chars` are truncated for display; the full
    /// bytes remain in the file.
    pub fn read_lines<R: Read + Seek>(
        &self,
        file: &mut R,
        start_line: u64,
        count: usize,
        max_line_chars: usize,
    ) -> FileEngineResult<Vec<String>> {
        let mut out = Vec::with_capacity(count);
        let start = start_line as usize;
        for i in start..start + count {
            let Some(start_off) = self.offsets.get(i).copied() else {
                break;
            };
            let end_off = self.offsets.get(i + 1).copied().unwrap_or(self.file_size);
            let len = (end_off - start_off) as usize;
            let mut buf = vec![0u8; len];
            if len > 0 {
                file.seek(SeekFrom::Start(start_off))
                    .map_err(|e| FileEngineError::Encoding(e.to_string()))?;
                Self::read_exact_at(file, &mut buf)?;
            }
            let mut text = String::from_utf8_lossy(&buf).into_owned();
            if text.ends_with('\n') {
                text.pop();
            }
            if text.ends_with('\r') {
                text.pop();
            }
            if text.chars().count() > max_line_chars {
                let keep: String = text.chars().take(max_line_chars).collect();
                text = format!("{keep}…");
            }
            out.push(text);
        }
        Ok(out)
    }

    fn read_exact_at<R: Read>(file: &mut R, buf: &mut [u8]) -> FileEngineResult<()> {
        file.read_exact(buf)
            .map_err(|e| FileEngineError::Encoding(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_counts_lines() {
        let data = "alpha\nbeta\ngamma\n";
        let idx = LineIndex::build_from_bytes(data.as_bytes());
        assert_eq!(idx.total_lines(), 3);
        assert_eq!(idx.file_size() as usize, data.len());
    }

    #[test]
    fn paged_read_matches() {
        let data = "l1\nl2\nl3\nl4\nl5\n";
        let idx = LineIndex::build_from_bytes(data.as_bytes());
        let mut reader = std::io::Cursor::new(data.as_bytes());
        let page = idx.read_lines(&mut reader, 1, 2, 100).unwrap();
        assert_eq!(page, vec!["l2".to_string(), "l3".to_string()]);
    }

    #[test]
    fn long_line_truncated() {
        let data = "x".repeat(200) + "\n";
        let idx = LineIndex::build_from_bytes(data.as_bytes());
        let mut reader = std::io::Cursor::new(data.as_bytes());
        let page = idx.read_lines(&mut reader, 0, 1, 50).unwrap();
        assert!(page[0].ends_with('…'));
        assert!(page[0].chars().count() <= 51);
    }
}
