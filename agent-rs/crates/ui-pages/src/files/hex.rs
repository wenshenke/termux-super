//! HEX editor overlay state: working byte buffer, selection, jump offset and
//! text / wildcard byte search.
//!
//! The working buffer is a local copy of the last chunk fed by the host.
//! Saving crosses to the host through [`crate::UiAction::FilesHexSave`]; paged
//! load requests cross through [`crate::UiAction::FilesHexRequestChunk`].

use ui_core::TextEditorState;

use super::models::HexFeed;

/// Which HEX editor field owns the soft keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HexFocus {
    #[default]
    Main,
    Search,
    Jump,
}

/// Number of bytes rendered per row.
pub const BYTES_PER_ROW: usize = 16;

/// Mutable state of the HEX editor overlay.
#[derive(Clone, PartialEq, Debug)]
pub struct HexState {
    pub feed: HexFeed,
    /// Local working copy of the chunk.
    pub working: Vec<u8>,
    /// Selected byte index inside [`Self::working`]; `None` means no selection.
    pub selected: Option<usize>,
    pub focus: HexFocus,
    pub search: TextEditorState,
    pub jump: TextEditorState,
    modified: bool,
    /// Active match byte index in the working buffer.
    current_match: Option<usize>,
    /// Buffered high nibble awaiting a second hex digit, if any.
    pending_nibble: Option<u8>,
}

impl Default for HexState {
    fn default() -> Self {
        Self::from_feed(HexFeed::default())
    }
}

impl HexState {
    /// Build a HEX state from the host chunk feed.
    pub fn from_feed(feed: HexFeed) -> Self {
        let working = feed.bytes.clone();
        HexState {
            modified: feed.modified,
            feed,
            working,
            selected: None,
            focus: HexFocus::Main,
            search: TextEditorState::new(),
            jump: TextEditorState::new(),
            current_match: None,
            pending_nibble: None,
        }
    }

    /// Host snapshot again (e.g. after a reload or chunk append). Keeps the
    /// selection when it still points at a valid byte.
    pub fn reload(&mut self, feed: HexFeed) {
        let selected = self.selected;
        self.feed = feed.clone();
        self.working = feed.bytes;
        self.current_match = None;
        self.pending_nibble = None;
        self.modified = false;
        self.selected = selected.filter(|i| *i < self.working.len());
    }

    /// Which field owns the keyboard.
    pub fn focus(&self) -> HexFocus {
        self.focus
    }

    /// Focus the main byte grid.
    pub fn focus_main(&mut self) {
        self.focus = HexFocus::Main;
    }

    /// Focus an auxiliary field.
    pub fn focus_field(&mut self, focus: HexFocus) {
        self.focus = focus;
    }

    /// Borrow the editor backing the focused auxiliary field; `None` while the
    /// main byte grid owns the surface (hex input goes through
    /// [`Self::push_nibble`]).
    pub fn active_editor(&mut self) -> Option<&mut TextEditorState> {
        match self.focus {
            HexFocus::Main => None,
            HexFocus::Search => Some(&mut self.search),
            HexFocus::Jump => Some(&mut self.jump),
        }
    }

    /// Read-only view of the focused auxiliary field editor.
    pub fn active_editor_text(&self) -> Option<&TextEditorState> {
        match self.focus {
            HexFocus::Main => None,
            HexFocus::Search => Some(&self.search),
            HexFocus::Jump => Some(&self.jump),
        }
    }

    /// Local working bytes.
    pub fn working(&self) -> &[u8] {
        &self.working
    }

    /// Whether the buffer has unsaved changes.
    pub fn modified(&self) -> bool {
        self.modified
    }

    /// Select the byte at `index`, if it exists.
    pub fn select(&mut self, index: usize) {
        if index < self.working.len() {
            self.selected = Some(index);
            self.current_match = None;
        }
    }

    /// Total byte count of the current chunk.
    pub fn len(&self) -> usize {
        self.working.len()
    }

    /// True when the working buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.working.is_empty()
    }

    /// Parse an offset expression: accepts `0x` / `0X` hexadecimal, otherwise
    /// decimal. Returns `None` when the expression is empty or malformed.
    pub fn parse_offset(input: &str) -> Option<u64> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(hex) = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
        {
            u64::from_str_radix(hex, 16).ok()
        } else {
            trimmed.parse::<u64>().ok()
        }
    }

    /// Jump to the absolute offset typed in the jump field. Returns the
    /// resolved offset, clamped to the chunk.
    pub fn apply_jump(&mut self) -> Option<u64> {
        let target = Self::parse_offset(self.jump.text())?;
        let rel = target.saturating_sub(self.feed.offset);
        let rel = rel.min(self.working.len() as u64) as usize;
        self.selected = Some(rel);
        self.current_match = None;
        Some(target)
    }

    /// Parse the search field into a byte pattern. Two-digit hex pairs describe
    /// exact bytes; `??` is a wildcard matching any byte. Returns `None` when
    /// the pattern is malformed.
    pub fn pattern(&self) -> Option<Vec<Option<u8>>> {
        let tokens: Vec<&str> = self.search.text().split_whitespace().collect();
        if tokens.is_empty() {
            return None;
        }
        let mut pattern = Vec::new();
        for token in tokens {
            if token == "??" {
                pattern.push(None);
                continue;
            }
            if token.len() != 2 {
                return None;
            }
            let byte = u8::from_str_radix(token, 16).ok()?;
            pattern.push(Some(byte));
        }
        Some(pattern)
    }

    /// Find the next match of the wildcard pattern. Returns the working-buffer
    /// index when a match was found.
    pub fn find_next(&mut self) -> Option<usize> {
        let pattern = self.pattern()?;
        if pattern.is_empty() {
            return None;
        }
        let from = self
            .current_match
            .map(|i| i + 1)
            .unwrap_or(self.selected.unwrap_or(0));
        let start = from.min(self.working.len());
        for i in start..=self.working.len().saturating_sub(pattern.len()) {
            let matches = pattern
                .iter()
                .enumerate()
                .all(|(j, expected)| match expected {
                    Some(byte) => self.working.get(i + j) == Some(byte),
                    None => self.working.get(i + j).is_some(),
                });
            if matches {
                self.current_match = Some(i);
                self.selected = Some(i);
                return Some(i);
            }
        }
        None
    }

    /// Feed a hex nibble typed by the user into the selected byte. A second
    /// nibble completes the byte; the first nibble is buffered.
    pub fn push_nibble(&mut self, digit: u8) {
        let Some(index) = self.selected else {
            return;
        };
        if index >= self.working.len() {
            return;
        }
        match self.pending_nibble {
            Some(high) => {
                self.working[index] = (high << 4) | (digit & 0x0F);
                self.pending_nibble = None;
                self.modified = true;
                self.selected = Some((index + 1).min(self.working.len().saturating_sub(1)));
            }
            None => {
                self.pending_nibble = Some(digit & 0x0F);
            }
        }
    }

    /// Reset the pending high nibble (e.g. when the selection moves).
    pub fn clear_pending(&mut self) {
        self.pending_nibble = None;
    }
}
