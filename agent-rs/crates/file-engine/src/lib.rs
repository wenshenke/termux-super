//! # file-engine
//!
//! Pure-Rust file manager engine for the Termux Agent third screen (design 8.4).
//!
//! This crate holds **only** logic: no Android / JNI / UI dependency lives here.
//! It is consumed by `ui-pages` and `ext-files-ui`.
//!
//! ## Modules
//!
//! - [`fs_ops`] — local filesystem operations: listing, stat, recursive size,
//!   copy/move with conflict policies and progress, trash, entry creation,
//!   batch rename, directory comparison.
//! - [`privilege`] — permission mode detection, persistent Root `su` channel
//!   and Shizuku `rish` channel, plus the [`privilege::FsBackend`] abstraction.
//! - [`archive`] — archive browsing / extraction / creation (zip, 7z, tar
//!   family, rar via CLI), "open archive as folder" semantics.
//! - [`text`] — encoding detection, large-file line index, lightweight syntax
//!   highlighter, editor buffer.
//! - [`hex`] — random-access HEX viewer/editor with wildcard search.
//! - [`sqlite`] — SQLite viewer with WAL snapshot, paged queries, CSV export.
//! - [`toolchain`] — `ToolchainRunner` over the bridge `ShellRunner`, APK
//!   parsing, jadx / apktool pipelines and installed-app data structures.

pub mod archive;
pub mod error;
pub mod fs_ops;
pub mod hex;
pub mod privilege;
pub mod sqlite;
pub mod text;
pub mod toolchain;

pub use error::{FileEngineError, FileEngineResult};

/// Fac aggregating the engine services. Constructed once by the assembly layer
/// and passed to the file manager UI.
#[derive(Clone, Default)]
pub struct FileEngine {}

impl FileEngine {
    /// Create a new engine facade.
    pub fn new() -> Self {
        Self {}
    }
}
