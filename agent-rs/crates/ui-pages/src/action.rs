//! Actions emitted by the page layer in response to taps, IME commands,
//! lifecycle events or reducer outcomes.
//!
//! The shell (`android-shell`) translates these into JNI / runtime calls:
//! [`UiAction::SendCommand`] is forwarded to the agent session as an
//! [`AgentCommand`](agent_protocol::AgentCommand); the rest map to host-side
//! navigation, haptics, clipboard, native surfaces and bridge calls. The page
//! layer never touches the kernel, bridges or Android directly.

use agent_protocol::AgentCommand;
use serde_json::Value;

/// Strength of the haptic pulse requested by a control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HapticKind {
    /// Light tap on a plain control.
    Light,
    /// Toggle / switch flip.
    Toggle,
    /// Four-screen pane switch.
    Pane,
    /// Confirmation / destructive press.
    Medium,
}

/// File-manager batch / single entry operation.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FilesOp {
    /// Open the entry (folder: navigate; file: preview).
    Open,
    Copy,
    Move,
    Delete,
    Rename,
    Compress,
    Properties,
    Share,
    HandToAgent,
    SelectAll,
    InvertSelection,
    NewFile,
    NewFolder,
    NewLink,
}

/// Chrome-level action requested from the fullscreen browser bars.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BrowserChromeAction {
    Back,
    Forward,
    Reload,
    Bookmarks,
    Menu,
    OpenTabs,
    CloseTab,
}

/// Outcome of a page interaction or reducer step.
#[derive(Clone, PartialEq, Debug)]
pub enum UiAction {
    /// Forward an agent command to the runtime session.
    SendCommand(AgentCommand),
    /// Switch the outer pager to the given page id.
    RequestPageSwitch(i32),
    /// Open a browser tab; `background` loads it without raising the activity.
    OpenBrowserTab {
        url: Option<String>,
        background: bool,
    },
    /// Bring an existing tab into the foreground of the fullscreen browser.
    ShowBrowserTab(String),
    /// Close the given browser tab.
    CloseBrowserTab(String),
    /// Play a haptic pulse.
    Haptic(HapticKind),
    /// Mark the current surface dirty; the shell should schedule a redraw.
    Invalidate,
    /// Copy text to the system clipboard.
    CopyToClipboard(String),
    /// Open a local file preview through the host viewer.
    OpenFilePreview(String),
    /// Answer an extension-raised prompt (see `UiPromptRequest`).
    RespondUiPrompt {
        prompt_id: String,
        value: Option<Value>,
    },
    /// File-manager operation on the given pane and entry indices.
    FilesOperation {
        pane: usize,
        op: FilesOp,
        indices: Vec<usize>,
    },
    /// Navigate a files pane to a path.
    FilesNavigate { pane: usize, path: String },
    /// Switch the terminal chrome to the session at the given index.
    TerminalSwitch(usize),
    /// Create a new terminal session.
    TerminalNew,
    /// Send an extra-key / combination key to the native terminal.
    TerminalKey(String),
    /// Browser fullscreen chrome action.
    BrowserChrome(BrowserChromeAction),
    /// Ask the runtime to re-send the snapshot (used after reconnect / resume).
    RequestSnapshot,
}
