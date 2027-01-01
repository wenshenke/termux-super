//! Text editor overlay state: the main buffer, find / replace fields, goto-line
//! field and the active keyboard focus.
//!
//! The buffer lives in the page layer; undo / redo, caret movement and find /
//! replace operate locally. Persisting the buffer crosses to the host through
//! [`crate::UiAction::FilesEditorSave`].

use ui_core::gesture::ScrollableState;
use ui_core::TextEditorState;

use super::models::EditorFeed;

/// Which editor field owns the soft keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EditorFocus {
    #[default]
    Main,
    Find,
    Replace,
    Goto,
}

/// Selectable encoding options offered in the save-as sheet.
#[allow(dead_code)]
pub const ENCODINGS: &[&str] = &[
    "UTF-8",
    "UTF-8 BOM",
    "GB18030",
    "GBK",
    "Big5",
    "UTF-16LE",
    "UTF-16BE",
];
/// Selectable newline conventions offered in the save-as sheet.
#[allow(dead_code)]
pub const NEWLINES: &[&str] = &["LF", "CRLF"];

/// Mutable state of the text editor overlay.
#[derive(Clone, PartialEq, Debug)]
pub struct EditorState {
    pub feed: EditorFeed,
    pub editor: TextEditorState,
    pub focus: EditorFocus,
    pub find: TextEditorState,
    pub replace: TextEditorState,
    pub goto: TextEditorState,
    /// True once the local buffer diverges from the last saved state.
    modified: bool,
    /// Active match `(start, end)` byte range in the main buffer.
    current_match: Option<(usize, usize)>,
    /// Selected encoding for the next save.
    pub encoding: String,
    /// Selected newline convention for the next save.
    pub newline: String,
    /// Vertical scroll offset of the code area.
    pub scroll: ScrollableState,
}

impl Default for EditorState {
    fn default() -> Self {
        Self::from_feed(EditorFeed::default(), 0)
    }
}

impl EditorState {
    /// Build an editor state from the host feed, loading the whole text.
    pub fn from_feed(feed: EditorFeed, now_ms: u64) -> Self {
        let mut editor = TextEditorState::new();
        if !feed.text.is_empty() {
            editor.set_text(feed.text.clone(), now_ms);
        }
        let encoding = if feed.encoding.is_empty() {
            "UTF-8".to_string()
        } else {
            feed.encoding.clone()
        };
        let newline = if feed.newline.is_empty() {
            "LF".to_string()
        } else {
            feed.newline.clone()
        };
        EditorState {
            modified: feed.modified,
            feed,
            editor,
            focus: EditorFocus::Main,
            find: TextEditorState::new(),
            replace: TextEditorState::new(),
            goto: TextEditorState::new(),
            current_match: None,
            encoding,
            newline,
            scroll: ScrollableState::default(),
        }
    }

    /// Feed the host snapshot again (e.g. after a reload), keeping the caret
    /// when the text length still allows it.
    pub fn reload(&mut self, feed: EditorFeed, now_ms: u64) {
        let caret = self.editor.cursor();
        self.feed = feed.clone();
        self.editor.set_text(feed.text, now_ms);
        self.editor.set_cursor(caret.min(self.editor.text().len()));
        self.current_match = None;
        self.modified = false;
    }

    /// Which field currently owns the keyboard.
    pub fn focus(&self) -> EditorFocus {
        self.focus
    }

    /// Focus the main editing buffer.
    pub fn focus_main(&mut self) {
        self.focus = EditorFocus::Main;
    }

    /// Focus one of the auxiliary fields.
    pub fn focus_field(&mut self, focus: EditorFocus) {
        self.focus = focus;
    }

    /// Borrow the editor backing the focused field.
    pub fn active_editor(&mut self) -> &mut TextEditorState {
        match self.focus {
            EditorFocus::Main => &mut self.editor,
            EditorFocus::Find => &mut self.find,
            EditorFocus::Replace => &mut self.replace,
            EditorFocus::Goto => &mut self.goto,
        }
    }

    /// Read-only view of the focused field editor.
    pub fn active_editor_text(&self) -> &TextEditorState {
        match self.focus {
            EditorFocus::Main => &self.editor,
            EditorFocus::Find => &self.find,
            EditorFocus::Replace => &self.replace,
            EditorFocus::Goto => &self.goto,
        }
    }

    /// Whole main buffer text.
    pub fn text(&self) -> &str {
        self.editor.text()
    }

    /// Whether the buffer has unsaved changes.
    pub fn modified(&self) -> bool {
        self.modified
    }

    /// Mark the buffer saved (called after a successful save round trip).
    pub fn mark_saved(&mut self) {
        self.modified = false;
    }

    /// Mark the buffer dirty (called after any local mutation).
    fn touch(&mut self) {
        self.modified = true;
    }

    /// Insert a character from the auxiliary symbol bar into the main buffer.
    pub fn insert_symbol(&mut self, symbol: &str, now_ms: u64) {
        self.editor.insert_text(symbol, now_ms);
        self.touch();
    }

    /// Insert a tab at the caret.
    pub fn insert_tab(&mut self, now_ms: u64) {
        self.editor.insert_text("    ", now_ms);
        self.touch();
    }

    /// Move the caret one grapheme left.
    pub fn move_left(&mut self) {
        let caret = self.editor.cursor();
        self.editor.set_cursor(caret.saturating_sub(1));
    }

    /// Move the caret one grapheme right.
    pub fn move_right(&mut self) {
        let caret = self.editor.cursor();
        self.editor.set_cursor(caret + 1);
    }

    /// Move the caret to the start of the buffer.
    pub fn move_home(&mut self) {
        self.editor.set_cursor(0);
    }

    /// Move the caret to the end of the buffer.
    pub fn move_end(&mut self) {
        self.editor.set_cursor(self.editor.text().len());
    }

    /// Undo the last local mutation.
    pub fn undo(&mut self) -> bool {
        let ok = self.editor.undo();
        if ok {
            self.touch();
        }
        ok
    }

    /// Redo the last undone mutation.
    pub fn redo(&mut self) -> bool {
        let ok = self.editor.redo();
        if ok {
            self.touch();
        }
        ok
    }

    /// Find the next match of the find field from the current caret.
    pub fn find_next(&mut self) -> Option<usize> {
        let query = self.find.text().to_string();
        if query.is_empty() {
            return None;
        }
        let text = self.editor.text().to_string();
        let from = self.editor.cursor();
        let start = if let Some((_, end)) = self.current_match {
            end
        } else {
            from
        };
        let idx = text[start..].find(&query)? + start;
        self.current_match = Some((idx, idx + query.len()));
        self.editor.set_cursor(idx + query.len());
        Some(idx)
    }

    /// Replace the current match with the replace field content.
    pub fn replace_current(&mut self, now_ms: u64) -> bool {
        let Some((start, end)) = self.current_match else {
            return false;
        };
        let replacement = self.replace.text().to_string();
        let text = self.editor.text().to_string();
        if start > text.len() || end > text.len() {
            self.current_match = None;
            return false;
        }
        self.editor.select_range(start, end);
        self.editor.insert_text(&replacement, now_ms);
        self.current_match = None;
        self.touch();
        true
    }

    /// Replace every match in the buffer; returns the number replaced.
    pub fn replace_all(&mut self, now_ms: u64) -> usize {
        let query = self.find.text().to_string();
        let replacement = self.replace.text().to_string();
        if query.is_empty() {
            return 0;
        }
        let mut count = 0;
        loop {
            let text = self.editor.text().to_string();
            let Some(idx) = text.find(&query) else {
                break;
            };
            self.editor.select_range(idx, idx + query.len());
            self.editor.insert_text(&replacement, now_ms);
            count += 1;
        }
        self.current_match = None;
        if count > 0 {
            self.touch();
        }
        count
    }

    /// Jump to a 1-based line number; returns the clamped line number.
    pub fn goto_line(&mut self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        let text = self.editor.text();
        let mut offset = 0usize;
        let mut current = 1usize;
        for ch in text.chars() {
            if current >= line {
                break;
            }
            offset += ch.len_utf8();
            if ch == '\n' {
                current += 1;
            }
        }
        self.editor.set_cursor(offset);
        line
    }

    /// Current 1-based caret line (1 when the buffer is empty).
    pub fn caret_line(&self) -> usize {
        let text = self.editor.text();
        let before = &text[..self.editor.cursor().min(text.len())];
        before.chars().filter(|c| *c == '\n').count() + 1
    }

    /// Current caret column (1-based codepoint column on the line).
    pub fn caret_col(&self) -> usize {
        let text = self.editor.text();
        let before = &text[..self.editor.cursor().min(text.len())];
        let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        before[line_start..].chars().count() + 1
    }
}
