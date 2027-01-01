//! Pure-Rust text editor state and the IME bridge (spec §10.6).
//!
//! The editor holds the buffer, caret, selection and the active composing
//! range used by the soft keyboard. All indices are **byte offsets into the
//! UTF-8 buffer**, but every mutation is applied on Unicode codepoint / grapheme
//! boundaries so emoji and combining characters are never split in half.
//!
//! This module has no platform dependency: the Android shell drives it through
//! the `InputConnection` callbacks (`setComposingText`, `commitText`,
//! `deleteSurroundingText`, ...) and reads context back via the accessors.

use unicode_segmentation::UnicodeSegmentation;

/// A live IME composition: the range `[start, end)` in the buffer currently
/// occupied by the composing string, plus the composing string itself.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ComposingRange {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

const MAX_UNDO: usize = 100;

/// Mutable text state: buffer, caret, selection, composing range, undo/redo.
#[derive(Clone, PartialEq, Debug)]
pub struct TextEditorState {
    text: String,
    /// Caret byte index (always a valid UTF-8 boundary).
    cursor: usize,
    /// Selection anchor; `None` means a bare caret.
    anchor: Option<usize>,
    composing: Option<ComposingRange>,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// Timestamp (ms) of the last buffer mutation, drives caret blinking.
    last_change_ms: u64,
}

#[derive(Clone, PartialEq, Debug)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

impl Default for TextEditorState {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEditorState {
    /// Construct an empty editor.
    pub fn new() -> Self {
        TextEditorState {
            text: String::new(),
            cursor: 0,
            anchor: None,
            composing: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_change_ms: 0,
        }
    }

    /// Current buffer text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Caret byte index.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Selection anchor, if any.
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Current active composing range.
    pub fn composing(&self) -> Option<&ComposingRange> {
        self.composing.as_ref()
    }

    /// True when there is a non-empty selection.
    pub fn has_selection(&self) -> bool {
        self.anchor.is_some() && self.anchor.unwrap() != self.cursor
    }

    /// Inclusive selection bounds `(min, max)`.
    pub fn selection_bounds(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// Text before the caret (returned to the IME for context).
    pub fn text_before_cursor(&self) -> &str {
        &self.text[..self.cursor.min(self.text.len())]
    }

    /// Text after the caret (returned to the IME for context).
    pub fn text_after_cursor(&self) -> &str {
        &self.text[self.cursor.min(self.text.len())..]
    }

    /// Currently selected text.
    pub fn selected_text(&self) -> &str {
        match self.selection_bounds() {
            Some((start, end)) => self.range(start, end),
            None => "",
        }
    }

    fn range(&self, start: usize, end: usize) -> &str {
        let start = start.min(self.text.len());
        let end = end.min(self.text.len());
        &self.text[start..end]
    }

    /// Replace the whole buffer with `text` (clears selection and composing).
    pub fn set_text(&mut self, text: String, now_ms: u64) {
        self.push_undo();
        self.text = text;
        self.cursor = self.text.len();
        self.anchor = None;
        self.composing = None;
        self.touch(now_ms);
    }

    /// Place the caret at `index`, clearing any selection.
    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = clamp_boundary(&self.text, index);
        self.anchor = None;
    }

    /// Select the byte range `[start, end)`.
    pub fn select_range(&mut self, start: usize, end: usize) {
        let start = clamp_boundary(&self.text, start);
        let end = clamp_boundary(&self.text, end);
        self.anchor = Some(start);
        self.cursor = end;
    }

    /// Select the whole buffer.
    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    /// Collapse any selection to the caret.
    pub fn collapse_selection(&mut self) {
        self.anchor = None;
    }

    /// Push the current state onto the undo stack (clears redo).
    fn push_undo(&mut self) {
        self.undo_stack.push(Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn touch(&mut self, now_ms: u64) {
        self.last_change_ms = now_ms;
    }

    /// Insert `text` at the caret, replacing the current selection if any.
    pub fn insert_text(&mut self, value: &str, now_ms: u64) {
        if value.is_empty() {
            return;
        }
        self.push_undo();
        self.replace_selected_range(value);
        self.touch(now_ms);
    }

    /// Replace the selection (or insert at the caret) without pushing undo.
    fn replace_selected_range(&mut self, value: &str) {
        let (start, end) = match self.selection_bounds() {
            Some(bounds) => bounds,
            None => (self.cursor, self.cursor),
        };
        self.text.replace_range(start..end, value);
        self.cursor = start + value.len();
        self.anchor = None;
    }

    /// Remove the current selection (used by cut).
    pub fn delete_selection(&mut self, now_ms: u64) {
        if !self.has_selection() {
            return;
        }
        self.push_undo();
        let (start, end) = self.selection_bounds().unwrap();
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = None;
        self.touch(now_ms);
    }

    /// Delete one grapheme cluster before the caret.
    pub fn delete_backward(&mut self, now_ms: u64) {
        if self.has_selection() {
            self.delete_selection(now_ms);
            return;
        }
        if self.cursor == 0 {
            return;
        }
        self.push_undo();
        let start = prev_grapheme_boundary(&self.text, self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.touch(now_ms);
    }

    /// Delete one grapheme cluster after the caret.
    pub fn delete_forward(&mut self, now_ms: u64) {
        if self.has_selection() {
            self.delete_selection(now_ms);
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        self.push_undo();
        let end = next_grapheme_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..end, "");
        self.touch(now_ms);
    }

    /// Insert a newline at the caret.
    pub fn insert_newline(&mut self, now_ms: u64) {
        self.insert_text("\n", now_ms);
    }

    /// IME: start or update the active composing range.
    ///
    /// If a composition is already active, the previous composing text is
    /// replaced; otherwise the current selection (if any) is replaced.
    pub fn set_composing(&mut self, composing_text: &str, cursor_offset: usize, now_ms: u64) {
        match &self.composing {
            Some(range) => {
                let start = range.start;
                let end = range.end;
                self.text.replace_range(start..end, composing_text);
                self.composing = Some(ComposingRange {
                    start,
                    end: start + composing_text.len(),
                    text: composing_text.to_string(),
                });
                self.cursor =
                    clamp_boundary(&self.text, start + cursor_offset.min(composing_text.len()));
                self.anchor = None;
            }
            None => {
                self.push_undo();
                let (start, end) = match self.selection_bounds() {
                    Some(b) => b,
                    None => (self.cursor, self.cursor),
                };
                self.text.replace_range(start..end, composing_text);
                self.composing = Some(ComposingRange {
                    start,
                    end: start + composing_text.len(),
                    text: composing_text.to_string(),
                });
                self.cursor =
                    clamp_boundary(&self.text, start + cursor_offset.min(composing_text.len()));
                self.anchor = None;
            }
        }
        self.touch(now_ms);
    }

    /// IME: commit `committed_text`, replacing the active composing range.
    pub fn commit_composing(&mut self, committed_text: &str, now_ms: u64) {
        match &self.composing {
            Some(range) => {
                let start = range.start;
                let end = range.end;
                self.text.replace_range(start..end, committed_text);
                self.cursor = start + committed_text.len();
                self.anchor = None;
            }
            None => {
                self.replace_selected_range(committed_text);
            }
        }
        self.composing = None;
        self.touch(now_ms);
    }

    /// IME: finish composition without committing extra text.
    pub fn finish_composing(&mut self) {
        self.composing = None;
    }

    /// IME: delete `before` codepoints before the caret and `after` codepoints
    /// after it. Operates on codepoint boundaries, never splitting a multi-byte
    /// character.
    pub fn delete_surrounding_text(&mut self, before: usize, after: usize, now_ms: u64) {
        if self.has_selection() {
            self.delete_selection(now_ms);
            return;
        }
        if before == 0 && after == 0 {
            return;
        }
        self.push_undo();
        let end = advance_codepoints(&self.text, self.cursor, after);
        let start = retreat_codepoints(&self.text, self.cursor, before);
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.touch(now_ms);
    }

    /// Copy the selection to the caller (returns the selected text).
    pub fn copy(&self) -> String {
        self.selected_text().to_string()
    }

    /// Cut: copy the selection and remove it.
    pub fn cut(&mut self, now_ms: u64) -> String {
        let value = self.copy();
        self.delete_selection(now_ms);
        value
    }

    /// Paste `value` at the caret, replacing the selection.
    pub fn paste(&mut self, value: &str, now_ms: u64) {
        self.insert_text(value, now_ms);
    }

    /// Undo the last mutation. Returns true when an undo was applied.
    pub fn undo(&mut self) -> bool {
        let Some(snap) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.text = snap.text;
        self.cursor = snap.cursor;
        self.anchor = snap.anchor;
        self.composing = None;
        true
    }

    /// Redo the last undone mutation. Returns true when a redo was applied.
    pub fn redo(&mut self) -> bool {
        let Some(snap) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.text = snap.text;
        self.cursor = snap.cursor;
        self.anchor = snap.anchor;
        self.composing = None;
        true
    }

    /// Caret blink state: toggles every `interval_ms` since the last mutation.
    /// A non-empty selection hides the leading caret highlight.
    pub fn caret_visible(&self, now_ms: u64, interval_ms: u64) -> bool {
        if self.has_selection() {
            return false;
        }
        let elapsed = now_ms.saturating_sub(self.last_change_ms);
        (elapsed / interval_ms) % 2 == 0
    }

    /// Timestamp of the last buffer mutation.
    pub fn last_change_ms(&self) -> u64 {
        self.last_change_ms
    }
}

// ---------------------------------------------------------------------------
// Boundary helpers
// ---------------------------------------------------------------------------

fn clamp_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_grapheme_boundary(text: &str, index: usize) -> usize {
    let mut last = 0usize;
    for (start, _) in text.grapheme_indices(true) {
        if start >= index {
            break;
        }
        last = start;
    }
    last
}

fn next_grapheme_boundary(text: &str, index: usize) -> usize {
    let mut next = text.len();
    for (start, _) in text.grapheme_indices(true) {
        if start > index {
            next = start;
            break;
        }
    }
    next
}

fn retreat_codepoints(text: &str, mut index: usize, count: usize) -> usize {
    for _ in 0..count {
        if index == 0 {
            break;
        }
        index = text[..index]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
    }
    index
}

fn advance_codepoints(text: &str, index: usize, count: usize) -> usize {
    let mut remaining = count;
    for (i, _) in text.char_indices() {
        if i < index {
            continue;
        }
        if remaining == 0 {
            return i;
        }
        remaining -= 1;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composing_then_commit() {
        let mut editor = TextEditorState::new();
        editor.insert_text("你好", 0);
        // Start composing at the end.
        editor.set_composing("ni", 2, 10);
        assert!(editor.composing.is_some());
        assert_eq!(editor.text(), "你好ni");
        // Update composing.
        editor.set_composing("hao", 3, 20);
        assert_eq!(editor.text(), "你好hao");
        // Commit a committed character.
        editor.commit_composing("好", 30);
        assert!(editor.composing.is_none());
        assert_eq!(editor.text(), "你好好");
        assert_eq!(editor.cursor(), 9);
    }

    #[test]
    fn deletes_emoji_whole() {
        let mut editor = TextEditorState::new();
        editor.set_text("a😀b".to_string(), 0);
        // Place caret after the emoji.
        editor.set_cursor(5);
        editor.delete_backward(0);
        assert_eq!(editor.text(), "ab");
        assert_eq!(editor.cursor(), 1);
        editor.delete_forward(0);
        assert_eq!(editor.text(), "a");
    }

    #[test]
    fn selection_replacement_and_context() {
        let mut editor = TextEditorState::new();
        editor.set_text("abcde".to_string(), 0);
        editor.select_range(1, 3);
        assert_eq!(editor.selected_text(), "bc");
        editor.insert_text("x", 0);
        assert_eq!(editor.text(), "axde");
        assert_eq!(editor.text_before_cursor(), "ax");
        assert_eq!(editor.text_after_cursor(), "de");
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut editor = TextEditorState::new();
        editor.insert_text("hello", 0);
        editor.insert_text(" world", 1);
        assert_eq!(editor.text(), "hello world");
        assert!(editor.undo());
        assert_eq!(editor.text(), "hello");
        assert!(editor.undo());
        assert_eq!(editor.text(), "");
        assert!(editor.redo());
        assert_eq!(editor.text(), "hello");
        assert!(editor.redo());
        assert_eq!(editor.text(), "hello world");
    }

    #[test]
    fn delete_surrounding_text_by_codepoint() {
        let mut editor = TextEditorState::new();
        editor.set_text("abcde".to_string(), 0);
        editor.set_cursor(3);
        editor.delete_surrounding_text(1, 1, 0);
        assert_eq!(editor.text(), "abe");
        assert_eq!(editor.cursor(), 2);
    }

    #[test]
    fn copy_cut_paste() {
        let mut editor = TextEditorState::new();
        editor.set_text("abcde".to_string(), 0);
        editor.select_range(1, 3);
        let copied = editor.copy();
        assert_eq!(copied, "bc");
        let cut = editor.cut(0);
        assert_eq!(cut, "bc");
        assert_eq!(editor.text(), "ade");
        editor.paste("xy", 0);
        assert_eq!(editor.text(), "axyde");
    }

    #[test]
    fn caret_blink_toggles() {
        let mut editor = TextEditorState::new();
        editor.set_text("abc".to_string(), 1000);
        assert!(editor.caret_visible(1000, 500));
        assert!(editor.caret_visible(1499, 500));
        assert!(!editor.caret_visible(1500, 500));
        editor.select_range(0, 2);
        assert!(!editor.caret_visible(1500, 500));
    }

    #[test]
    fn composing_replaces_selection() {
        let mut editor = TextEditorState::new();
        editor.set_text("abc".to_string(), 0);
        editor.select_range(0, 3);
        editor.set_composing("甲", 1, 0);
        assert_eq!(editor.text(), "甲");
        editor.commit_composing("乙", 1);
        assert_eq!(editor.text(), "乙");
    }
}
