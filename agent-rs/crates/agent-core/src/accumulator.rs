//! Rolling output buffer for the `bash` tool (design 6.1.1).
//!
//! Keeps only the tail window in memory (last 2000 lines, ≤50 KiB), while the
//! complete stream is spilled byte-for-byte to a temp file the first time the
//! window overflows. The spill file records every byte received, so it can be
//! read back segment-by-segment with the `read` tool.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

use uuid::Uuid;

/// Default retained line count.
pub const MAX_LINES: usize = 2000;
/// Default retained byte budget (50 KiB).
pub const MAX_BYTES: usize = 50 * 1024;

/// Rolling tail buffer with lazy full-output spill.
#[derive(Debug)]
pub struct OutputAccumulator {
    max_lines: usize,
    max_bytes: usize,
    tail: String,
    tail_lines: usize,
    total_lines: u64,
    total_bytes: u64,
    spilled_path: Option<PathBuf>,
    spill_file: Option<File>,
    truncated: bool,
    temp_dir: Option<PathBuf>,
}

impl OutputAccumulator {
    /// Create an empty accumulator. `temp_dir` is where the spill log is
    /// created when the output first overflows.
    pub fn new(temp_dir: Option<PathBuf>) -> Self {
        Self {
            max_lines: MAX_LINES,
            max_bytes: MAX_BYTES,
            tail: String::new(),
            tail_lines: 0,
            total_lines: 0,
            total_bytes: 0,
            spilled_path: None,
            spill_file: None,
            truncated: false,
            temp_dir,
        }
    }

    /// Append a chunk of output. Bytes are forwarded to the spill file once it
    /// has been opened; the in-memory tail is trimmed to the window.
    pub fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.total_bytes += text.len() as u64;
        let newlines = text.matches('\n').count() as u64;
        self.total_lines += newlines;

        if let Some(file) = self.spill_file.as_mut() {
            let _ = file.write_all(text.as_bytes());
            let _ = file.flush();
        }

        self.tail.push_str(text);
        self.tail_lines += newlines as usize;

        let overflow = self.tail_lines > self.max_lines || self.tail.len() > self.max_bytes;
        if overflow && self.spill_file.is_none() {
            self.open_spill();
        }
        self.trim_tail();
    }

    /// Current tail preview (the window retained in memory).
    pub fn preview(&self) -> String {
        self.tail.clone()
    }

    /// Path of the full-output spill file, when one was opened.
    pub fn full_output_path(&self) -> Option<PathBuf> {
        self.spilled_path.clone()
    }

    /// Whether the output exceeded the in-memory window and was truncated.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Total bytes received on stdout/stderr combined.
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// Total newline-delimited line count of the full stream.
    pub fn total_lines(&self) -> u64 {
        self.total_lines
    }

    /// Close the spill file and flush pending writes.
    pub fn finish(&mut self) {
        if let Some(mut file) = self.spill_file.take() {
            let _ = file.flush();
            let _ = file.sync_all();
        }
    }

    fn open_spill(&mut self) {
        let dir = self
            .temp_dir
            .clone()
            .or_else(|| std::env::var("TMPDIR").ok().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("pi-bash-{}.log", Uuid::new_v4()));
        if let Ok(mut file) = File::create(&path) {
            // Persist everything accumulated so far, byte-for-byte.
            let _ = file.write_all(self.tail.as_bytes());
            let _ = file.flush();
            self.spill_file = Some(file);
            self.spilled_path = Some(path);
            self.truncated = true;
        }
    }

    fn trim_tail(&mut self) {
        // Drop whole lines until within the line budget.
        while self.tail_lines > self.max_lines {
            let Some(idx) = self.tail.find('\n') else {
                break;
            };
            self.tail.drain(..=idx);
            self.tail_lines = self.tail.matches('\n').count();
        }
        // Byte budget: keep the last `max_bytes` bytes at a char boundary.
        if self.tail.len() > self.max_bytes {
            let cutoff = self.tail.len() - self.max_bytes;
            let mut start = cutoff;
            while !self.tail.is_char_boundary(start) {
                start += 1;
            }
            self.tail.drain(..start);
            self.tail_lines = self.tail.matches('\n').count();
            self.truncated = true;
        }
    }
}

impl Drop for OutputAccumulator {
    fn drop(&mut self) {
        self.finish();
    }
}
