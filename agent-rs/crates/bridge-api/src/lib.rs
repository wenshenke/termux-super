//! Platform abstraction layer: pure-Rust traits that separate *what* the
//! agent can do (run shell commands, drive the visible terminal, drive the
//! in-app browser, reveal files in the file manager UI) from *where/how* it is
//! implemented (Android JNI/AIDL in `android-shell`, or local mocks for tests).
//!
//! Nothing in this crate knows about Android, UI or the agent loop.

pub mod browser;
pub mod error;
pub mod files_ui;
pub mod shell;
pub mod terminal;

use std::sync::Arc;

pub use browser::*;
pub use error::*;
pub use files_ui::*;
pub use shell::*;
pub use terminal::*;

/// Bundle of host bridges injected into the runtime / extensions.
#[derive(Clone)]
pub struct HostBridges {
    pub shell: Arc<dyn ShellRunner>,
    pub terminal: Arc<dyn TerminalBridge>,
    pub browser: Arc<dyn BrowserBridge>,
    pub files_ui: Arc<dyn FilesUiBridge>,
}
