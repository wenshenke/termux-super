//! Stable page identifiers shared by the Rust page layer and the Android shell.
//!
//! The outer four-screen pager (design §8.1) hosts one self-drawn surface per
//! id. Id `2` is the native terminal page: the shell embeds the original
//! `TerminalView` there and no Rust surface is painted for it.

/// Agent conversation page (self-drawn).
pub const PAGE_AGENT: i32 = 1;
/// Native terminal page: no self-drawn surface; the host embeds `TerminalView`.
pub const PAGE_TERMINAL_NATIVE: i32 = 2;
/// File manager page (self-drawn dual-pane).
pub const PAGE_FILES: i32 = 3;
/// Browser overview / panel page (self-drawn).
pub const PAGE_BROWSER_PANEL: i32 = 4;
/// Fullscreen browser activity top bar (self-drawn chrome).
pub const PAGE_BROWSER_FULLSCREEN_TOP: i32 = 40;
/// Fullscreen browser activity bottom bar (self-drawn chrome).
pub const PAGE_BROWSER_FULLSCREEN_BOTTOM: i32 = 41;
/// Terminal chrome strip (top bar + extra keys) over the native terminal.
pub const PAGE_TERMINAL_CHROME: i32 = 50;

/// Every page id the page layer knows how to render itself.
pub const SELF_DRAWN_PAGES: &[i32] = &[
    PAGE_AGENT,
    PAGE_FILES,
    PAGE_BROWSER_PANEL,
    PAGE_BROWSER_FULLSCREEN_TOP,
    PAGE_BROWSER_FULLSCREEN_BOTTOM,
    PAGE_TERMINAL_CHROME,
];

/// Human-readable label for a page id (used by the four-screen switcher).
pub fn page_label(page_id: i32) -> &'static str {
    match page_id {
        PAGE_AGENT => "Agent",
        PAGE_TERMINAL_NATIVE | PAGE_TERMINAL_CHROME => "Terminal",
        PAGE_FILES => "Files",
        PAGE_BROWSER_PANEL | PAGE_BROWSER_FULLSCREEN_TOP | PAGE_BROWSER_FULLSCREEN_BOTTOM => {
            "Browser"
        }
        _ => "Unknown",
    }
}
