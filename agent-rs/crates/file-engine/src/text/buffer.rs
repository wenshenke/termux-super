//! In-memory editor buffer with line-based edits, undo/redo, find/replace and
//! atomic save that preserves the source encoding and line ending.

use std::collections::VecDeque;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use regex::Regex;
use uuid::Uuid;

use super::encoding::{encode, LineEnding, TextEncoding};
use crate::error::{FileEngineError, FileEngineResult};

/// A (line, byte column) cursor position.
pub type Position = (usize, usize);

/// One recorded edit with its inverse, so undo/redo stays correct even for
/// multi-line edits.
#[derive(Debug, Clone)]
enum EditOp {
    Insert {
        start: Position,
        end: Position,
        text: String,
    },
    Delete {
        start: Position,
        end: Position,
        text: String,
    },
}

/// A find result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub text: String,
}

/// Editor buffer backed by a list of lines.
#[derive(Debug, Clone)]
pub struct EditorBuffer {
    lines: Vec<String>,
    undo: VecDeque<EditOp>,
    redo: VecDeque<EditOp>,
    max_history: usize,
}

impl Default for EditorBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorBuffer {
    /// Create an empty buffer with a single empty line.
    pub fn new() -> Self {
        Self::with_history_limit(200)
    }

    /// Create a buffer with a bounded undo/redo history.
    pub fn with_history_limit(max_history: usize) -> Self {
        Self {
            lines: vec![String::new()],
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            max_history,
        }
    }

    /// Build a buffer from plain text.
    pub fn from_text(text: &str) -> Self {
        let lines: Vec<String> = text
            .replace("\r\n", "\n")
            .split('\n')
            .map(|s| s.to_string())
            .collect();
        let mut buffer = Self::new();
        buffer.lines = if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        };
        buffer
    }

    /// Current number of lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Get one line (clamped).
    pub fn line(&self, index: usize) -> &str {
        self.lines.get(index).map(|s| s.as_str()).unwrap_or("")
    }

    /// Full text with LF line endings.
    pub fn to_text(&self) -> String {
        self.lines.join("\n")
    }

    fn push_undo(&mut self, op: EditOp) {
        self.undo.push_back(op);
        if self.undo.len() > self.max_history {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    /// Insert `text` at `(line, col)`. `text` may contain newlines.
    /// Returns the end position after insertion.
    pub fn insert_text(&mut self, line: usize, col: usize, text: &str) -> Position {
        if text.is_empty() {
            return (line, col);
        }
        let line = line.min(self.lines.len().saturating_sub(1));
        let current = self.lines[line].clone();
        let col = col.min(current.len());
        let parts: Vec<&str> = text.split('\n').collect();

        let end = if parts.len() == 1 {
            self.lines[line] = format!("{}{}{}", &current[..col], text, &current[col..]);
            (line, col + text.len())
        } else {
            let before = &current[..col];
            let after = &current[col..];
            self.lines[line] = format!("{before}{}", parts[0]);
            let mut new_lines: Vec<String> = parts[1..parts.len() - 1]
                .iter()
                .map(|s| s.to_string())
                .collect();
            new_lines.push(format!("{}{}", parts[parts.len() - 1], after));
            self.lines.splice(line + 1..line + 1, new_lines);
            let last_line = line + parts.len() - 1;
            (last_line, parts[parts.len() - 1].len())
        };

        self.push_undo(EditOp::Insert {
            start: (line, col),
            end,
            text: text.to_string(),
        });
        end
    }

    /// Delete the range between two positions; returns the deleted text and end.
    pub fn delete_range(&mut self, start: Position, end: Position) -> String {
        let (l1, c1) = start;
        let (l2, c2) = end;
        if l1 > l2 || (l1 == l2 && c1 >= c2) {
            return String::new();
        }
        let mut deleted = String::new();
        if l1 == l2 {
            let line = self.lines[l1].clone();
            deleted = line[c1..c2].to_string();
            self.lines[l1] = format!("{}{}", &line[..c1], &line[c2..]);
        } else {
            let first = self.lines[l1].clone();
            deleted.push_str(&first[c1..]);
            deleted.push('\n');
            for line in self.lines.iter().take(l2).skip(l1 + 1) {
                deleted.push_str(line);
                deleted.push('\n');
            }
            let last = self.lines[l2].clone();
            deleted.push_str(&last[..c2]);
            self.lines[l1] = format!("{}{}", &first[..c1], &last[c2..]);
            self.lines.drain(l1 + 1..=l2);
        }
        self.push_undo(EditOp::Delete {
            start,
            end,
            text: deleted.clone(),
        });
        deleted
    }

    /// Replace the selection at `(start, end)` with `text`.
    pub fn replace_selection(&mut self, start: Position, end: Position, text: &str) {
        self.delete_range(start, end);
        self.insert_text(start.0, start.1, text);
    }

    /// Undo the last edit. Returns `true` when an edit was undone.
    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo.pop_back() else {
            return false;
        };
        match op {
            EditOp::Insert { start, end, text } => {
                self.delete_range(start, end);
                self.redo.push_back(EditOp::Insert { start, end, text });
            }
            EditOp::Delete { start, text, .. } => {
                self.insert_text(start.0, start.1, &text);
                self.redo.push_back(EditOp::Delete {
                    start,
                    end: start,
                    text,
                });
            }
        }
        true
    }

    /// Redo the last undone edit.
    pub fn redo(&mut self) -> bool {
        let Some(op) = self.redo.pop_back() else {
            return false;
        };
        match op {
            EditOp::Insert { start, end, text } => {
                self.insert_text(start.0, start.1, &text);
                self.undo.push_back(EditOp::Insert { start, end, text });
            }
            EditOp::Delete { start, end, text } => {
                self.delete_range(start, end);
                self.undo.push_back(EditOp::Delete { start, end, text });
            }
        }
        true
    }

    /// Find all matches for `pattern`.
    pub fn find_all(&self, pattern: &str, is_regex: bool) -> FileEngineResult<Vec<TextMatch>> {
        if pattern.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        if is_regex {
            let re =
                Regex::new(pattern).map_err(|e| FileEngineError::InvalidArgument(e.to_string()))?;
            for (idx, line) in self.lines.iter().enumerate() {
                for m in re.find_iter(line) {
                    out.push(TextMatch {
                        line: idx,
                        col: m.start(),
                        len: m.len(),
                        text: m.as_str().to_string(),
                    });
                }
            }
        } else {
            for (idx, line) in self.lines.iter().enumerate() {
                let mut from = 0;
                while let Some(col) = line[from..].find(pattern) {
                    let col = from + col;
                    out.push(TextMatch {
                        line: idx,
                        col,
                        len: pattern.len(),
                        text: pattern.to_string(),
                    });
                    from = col + pattern.len();
                }
            }
        }
        Ok(out)
    }

    /// Replace every match; returns the number of replacements.
    pub fn replace_all(
        &mut self,
        pattern: &str,
        replacement: &str,
        is_regex: bool,
    ) -> FileEngineResult<u64> {
        let matches = self.find_all(pattern, is_regex)?;
        // Walk backward so earlier positions stay valid.
        let mut count = 0;
        for m in matches.iter().rev() {
            self.replace_selection((m.line, m.col), (m.line, m.col + m.len), replacement);
            count += 1;
        }
        Ok(count)
    }

    /// Save the buffer atomically, encoding with the given settings.
    ///
    /// The file mode (permissions) is preserved when the target already exists.
    pub fn save_with(
        &self,
        path: &str,
        encoding: TextEncoding,
        line_ending: LineEnding,
        bom: bool,
    ) -> FileEngineResult<()> {
        let bytes = encode(&self.to_text(), encoding, line_ending, bom)?;
        let dest = Path::new(path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| FileEngineError::from_io_path(e, &parent.to_string_lossy()))?;
        }

        let mode = fs::metadata(dest).ok().map(|m| m.permissions().mode());

        let tmp = dest.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
        fs::write(&tmp, &bytes)
            .map_err(|e| FileEngineError::from_io_path(e, &tmp.to_string_lossy()))?;
        if let Some(mode) = mode {
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
        }
        fs::rename(&tmp, dest).map_err(|e| FileEngineError::from_io_path(e, path))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_undo() {
        let mut b = EditorBuffer::from_text("abc");
        b.insert_text(0, 0, "x");
        assert_eq!(b.to_text(), "xabc");
        assert!(b.undo());
        assert_eq!(b.to_text(), "abc");
        assert!(b.redo());
        assert_eq!(b.to_text(), "xabc");
    }

    #[test]
    fn multiline_insert_undo() {
        let mut b = EditorBuffer::from_text("a\nb");
        b.insert_text(0, 1, "x\ny");
        assert_eq!(b.to_text(), "ax\ny\nb");
        assert!(b.undo());
        assert_eq!(b.to_text(), "a\nb");
        assert!(b.redo());
        assert_eq!(b.to_text(), "ax\ny\nb");
    }

    #[test]
    fn find_and_replace() {
        let mut b = EditorBuffer::from_text("foo foo");
        let matches = b.find_all("foo", false).unwrap();
        assert_eq!(matches.len(), 2);
        let n = b.replace_all("foo", "bar", false).unwrap();
        assert_eq!(n, 2);
        assert_eq!(b.to_text(), "bar bar");
    }

    #[test]
    fn regex_replace() {
        let mut b = EditorBuffer::from_text("a1 b22");
        let n = b.replace_all(r"\d+", "#", true).unwrap();
        assert_eq!(n, 2);
        assert_eq!(b.to_text(), "a# b#");
    }
}
