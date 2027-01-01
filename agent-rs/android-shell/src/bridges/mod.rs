//! Host bridge implementations: shell runner, terminal bridge, browser bridge
//! and files-UI bridge. The JNI-backed bridges call into the Java side through
//! static methods of the existing Java bridge facade classes.

pub mod browser;
pub mod files_ui;
pub mod shell;
pub mod terminal;

pub use browser::JniBrowserBridge;
pub use files_ui::JniFilesUiBridge;
pub use shell::AndroidShellRunner;
pub use terminal::JniTerminalBridge;
