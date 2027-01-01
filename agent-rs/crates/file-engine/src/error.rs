//! Unified error type for the whole `file-engine` crate.
//!
//! Every public fallible API returns [`FileEngineError`]. Errors carry a stable
//! machine-readable code so the UI layer can render a localized panel and
//! decide whether retrying (e.g. after granting Root/Shizuku) makes sense.

use std::io;

use thiserror::Error;

/// Stable machine-readable codes attached to [`FileEngineError`].
pub mod code {
    /// Path does not exist.
    pub const NOT_FOUND: &str = "not_found";
    /// Access denied (Linux `EACCES`/`EPERM`).
    pub const PERMISSION_DENIED: &str = "permission_denied";
    /// Path already exists and the operation would overwrite it.
    pub const ALREADY_EXISTS: &str = "already_exists";
    /// Argument is malformed (bad path, bad offset, bad encoding name, ...).
    pub const INVALID_ARGUMENT: &str = "invalid_argument";
    /// External CLI tool is not installed on this host.
    pub const TOOL_UNAVAILABLE: &str = "tool_unavailable";
    /// The operation needs Root or Shizuku that is not available.
    pub const PRIVILEGE_REQUIRED: &str = "privilege_required";
    /// Background task was cancelled.
    pub const CANCELLED: &str = "cancelled";
    /// A running background task hit a conflict that the policy cannot resolve.
    pub const CONFLICT: &str = "conflict";
    /// Format/operation is not supported on this host.
    pub const UNSUPPORTED: &str = "unsupported";
}

/// Errors produced by the file engine.
#[derive(Debug, Error)]
pub enum FileEngineError {
    /// OS / filesystem I/O failure.
    #[error("io error: {0}")]
    Io(#[from] io::Error),

    /// Path does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// Permission denied; carries a short hint on how to proceed.
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    /// Target path already exists.
    #[error("already exists: {0}")]
    AlreadyExists(String),

    /// Malformed argument (bad offset, bad rule, bad encoding, ...).
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Archive parse / open / extract failure.
    #[error("archive error: {0}")]
    Archive(String),

    /// Text encoding detection/decoding failure.
    #[error("encoding error: {0}")]
    Encoding(String),

    /// SQLite engine failure.
    #[error("sqlite error: {0}")]
    Sqlite(String),

    /// External CLI tool (7z/unrar/apktool/...) is not installed.
    #[error("tool unavailable: {tool} ({hint})")]
    ToolUnavailable {
        /// Tool / command name that was probed.
        tool: String,
        /// Installation hint shown in the UI.
        hint: String,
    },

    /// Toolchain command failed (non-zero exit, parse failure, ...).
    #[error("toolchain error: {0}")]
    Toolchain(String),

    /// The operation needs Root or Shizuku that is not currently available.
    #[error("privilege required: {0}")]
    PrivilegeRequired(String),

    /// Privilege/root channel crashed or closed unexpectedly.
    #[error("channel closed: {0}")]
    ChannelClosed(String),

    /// Background task was cancelled.
    #[error("operation cancelled")]
    Cancelled,

    /// Unresolved destination conflict.
    #[error("conflict: {0}")]
    Conflict(String),

    /// Operation not supported on this host / filesystem.
    #[error("unsupported: {0}")]
    Unsupported(String),
}

impl FileEngineError {
    /// Stable code used by the UI to pick a localized panel / retry action.
    pub fn code(&self) -> &'static str {
        match self {
            FileEngineError::NotFound(_) => code::NOT_FOUND,
            FileEngineError::PermissionDenied(_) => code::PERMISSION_DENIED,
            FileEngineError::AlreadyExists(_) => code::ALREADY_EXISTS,
            FileEngineError::InvalidArgument(_) => code::INVALID_ARGUMENT,
            FileEngineError::ToolUnavailable { .. } => code::TOOL_UNAVAILABLE,
            FileEngineError::PrivilegeRequired(_) => code::PRIVILEGE_REQUIRED,
            FileEngineError::Cancelled => code::CANCELLED,
            FileEngineError::Conflict(_) => code::CONFLICT,
            FileEngineError::Unsupported(_) => code::UNSUPPORTED,
            _ => "io",
        }
    }

    /// Human readable message (the `Display` string).
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// Convenience constructor for "not found".
    pub fn not_found(path: impl Into<String>) -> Self {
        FileEngineError::NotFound(path.into())
    }

    /// Convenience constructor for permission denied with guidance.
    pub fn permission_denied(path: impl Into<String>, hint: impl Into<String>) -> Self {
        FileEngineError::PermissionDenied(format!("{}: {}", path.into(), hint.into()))
    }

    /// Convenience constructor for tool-unavailable.
    pub fn tool_unavailable(tool: impl Into<String>, hint: impl Into<String>) -> Self {
        FileEngineError::ToolUnavailable {
            tool: tool.into(),
            hint: hint.into(),
        }
    }

    /// Map an OS error (e.g. from `io::Error::raw_os_error`) to the most specific variant.
    pub fn from_io_path(err: io::Error, path: &str) -> Self {
        match err.kind() {
            io::ErrorKind::NotFound => FileEngineError::not_found(path),
            io::ErrorKind::PermissionDenied => FileEngineError::permission_denied(
                path,
                "check file ownership or grant Root/Shizuku",
            ),
            io::ErrorKind::AlreadyExists => FileEngineError::AlreadyExists(path.to_string()),
            _ => FileEngineError::Io(err),
        }
    }
}

/// Convenient result alias used throughout the crate.
pub type FileEngineResult<T> = Result<T, FileEngineError>;
