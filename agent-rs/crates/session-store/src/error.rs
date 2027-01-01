//! Error type for the session-store crate.

use std::path::PathBuf;

use thiserror::Error;

/// All fallible operations of this crate return [`StoreError`].
#[derive(Debug, Error)]
pub enum StoreError {
    /// Filesystem I/O failure.
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A JSONL line could not be parsed (only the trailing half-line is tolerated
    /// by the session loader; see design U15).
    #[error("invalid JSON at {path}:{line}: {source}")]
    Json {
        path: PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },

    /// The session tree operation is invalid (unknown node id, broken chain, ...).
    #[error("session tree: {0}")]
    Tree(String),

    /// Config load/save failure.
    #[error("config: {0}")]
    Config(String),

    /// A requested session / skill / template does not exist.
    #[error("not found: {0}")]
    NotFound(String),
}

impl StoreError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn tree(msg: impl Into<String>) -> Self {
        Self::Tree(msg.into())
    }

    pub fn config(msg: impl Into<String>) -> Self {
        Self::Config(msg.into())
    }
}

/// Convenient result alias.
pub type StoreResult<T> = Result<T, StoreError>;
