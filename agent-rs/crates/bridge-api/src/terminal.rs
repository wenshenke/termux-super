//! `TerminalBridge`: access to the visible Termux terminal sessions (screen 2)
//! from the agent (design 9.2).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BridgeError;

/// One live PTY terminal session of `TermuxService`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionInfo {
    pub id: String,
    pub title: String,
    /// Current working directory or running process name (best effort).
    pub cwd_or_process: String,
    pub is_current_foreground: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub rows: u16,
    pub cols: u16,
}

/// Result of creating a terminal session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTerminalSession {
    pub session_id: String,
    pub title: String,
}

/// Snapshot of a terminal screen buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenReading {
    pub text: String,
    pub cursor_col: u16,
    pub cursor_row: u16,
    pub rows: u16,
    pub cols: u16,
    pub title: String,
    pub truncated: bool,
}

/// Bridge to the real `TerminalSession`s managed by `TermuxService`.
#[async_trait]
pub trait TerminalBridge: Send + Sync {
    /// List all live terminal sessions.
    async fn list_sessions(&self) -> Result<Vec<TerminalSessionInfo>, BridgeError>;

    /// Create a new PTY session (visible on screen 2 as well). `command` is an
    /// optional command to run instead of the login shell.
    async fn create_session(
        &self,
        command: Option<&str>,
        label: Option<&str>,
    ) -> Result<CreatedTerminalSession, BridgeError>;

    /// Write raw UTF-8 text to the session's stdin. Returns the number of bytes written.
    async fn send_text(&self, session_id: &str, text: &str) -> Result<usize, BridgeError>;

    /// Send named keys (`"ctrl+c"`, `"enter"`, `"esc"`, `"tab"`, `"up"`, `"down"`,
    /// `"left"`, `"right"`, `"home"`, `"end"`, `"pgup"`, `"pgdn"`, `"ctrl+d"`, ...).
    async fn send_keys(&self, session_id: &str, keys: &[String]) -> Result<(), BridgeError>;

    /// Read the current screen text plus up to `scrollback_lines` of history.
    /// `max_chars` truncates the returned text (0 = default 16000).
    async fn read_screen(
        &self,
        session_id: &str,
        scrollback_lines: u32,
        max_chars: u32,
    ) -> Result<ScreenReading, BridgeError>;

    /// Terminate the session and clean up its PTY.
    async fn close_session(&self, session_id: &str) -> Result<(), BridgeError>;
}
