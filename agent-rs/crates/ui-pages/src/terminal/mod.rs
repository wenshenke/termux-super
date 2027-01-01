//! Terminal chrome page: self-drawn top session-tab strip and the extra-keys
//! bar over the native terminal surface (design §8.3).
//!
//! The native `TerminalView` itself is embedded by the shell between the top
//! bar and the extra-keys strip; this module only owns the chrome state and
//! the actions a chrome tap can trigger.

pub mod view;

use crate::render::HitRegion;
use ui_core::Point;

/// A terminal session shown as a tab in the top strip.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TerminalSessionView {
    /// Short tab label (session index / title).
    pub title: String,
    /// Foreground process name (`bash`, `ssh`, `vim`, …).
    pub process: String,
}

/// Self-drawn extra-key labels. The key mapping to original Termux key codes
/// lives in the shell; the page only names the chip.
pub const EXTRA_KEYS: &[&str] = &[
    "ESC", "CTRL", "ALT", "TAB", "←", "↑", "↓", "→", "HOME", "END", "PGUP", "PGDN",
];

/// Tap target for the terminal chrome.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TerminalHit {
    /// Switch to session at index.
    Switch(usize),
    /// Create a new session.
    New,
    /// Open the session overflow menu.
    Menu,
    /// Send an extra key label to the native terminal.
    ExtraKey(String),
}

/// Terminal chrome page state.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TerminalChromePage {
    sessions: Vec<TerminalSessionView>,
    active: usize,
    extra_keys_enabled: bool,
    hits: Vec<HitRegion<TerminalHit>>,
}

impl TerminalChromePage {
    /// Construct with the extra-keys strip enabled by default.
    pub fn new(extra_keys_enabled: bool) -> Self {
        TerminalChromePage {
            sessions: Vec::new(),
            active: 0,
            extra_keys_enabled,
            hits: Vec::new(),
        }
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Register a hit region for the current frame.
    pub fn add_hit(&mut self, rect: ui_core::geometry::Rect, target: TerminalHit) {
        self.hits.push(HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's hit regions.
    pub fn hit(&self, point: Point) -> Option<&TerminalHit> {
        crate::render::hit_at(&self.hits, point)
    }

    /// Replace the session list reported by the terminal service.
    pub fn set_sessions(&mut self, sessions: Vec<TerminalSessionView>) {
        self.sessions = sessions;
        if self.active >= self.sessions.len() {
            self.active = 0;
        }
    }

    /// Mark the active session index.
    pub fn set_active(&mut self, index: usize) {
        if index < self.sessions.len() {
            self.active = index;
        }
    }

    /// Toggle the extra-keys strip visibility.
    pub fn set_extra_keys_enabled(&mut self, enabled: bool) {
        self.extra_keys_enabled = enabled;
    }

    pub fn sessions(&self) -> &[TerminalSessionView] {
        &self.sessions
    }
    pub fn active(&self) -> usize {
        self.active
    }
    pub fn extra_keys_enabled(&self) -> bool {
        self.extra_keys_enabled
    }

    /// Switch to the session at `index` (bounds-checked).
    pub fn switch(&mut self, index: usize) -> Option<usize> {
        if index < self.sessions.len() {
            self.active = index;
            Some(index)
        } else {
            None
        }
    }
}
