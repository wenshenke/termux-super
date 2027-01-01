//! Errors produced by the runtime assembly layer.

use thiserror::Error;

/// Failure while constructing or driving an [`crate::AgentRuntime`].
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// Session store (JSONL / config) failure.
    #[error("session store: {0}")]
    Store(#[from] session_store::StoreError),

    /// Provider / model configuration failure.
    #[error("model configuration: {0}")]
    ModelConfig(String),

    /// Extension host initialization failure.
    #[error("extension host: {0}")]
    Extension(String),

    /// A requested session / path does not exist or is invalid.
    #[error("not found: {0}")]
    NotFound(String),

    /// Invalid runtime state transition (e.g. starting a second run).
    #[error("invalid state: {0}")]
    InvalidState(String),

    /// Generic I/O failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// Other assembly failure.
    #[error("{0}")]
    Other(String),
}

impl RuntimeError {
    /// Stable machine-readable code used in command replies / RPC errors.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Store(_) => "storage",
            Self::ModelConfig(_) => "model_config",
            Self::Extension(_) => "extension",
            Self::NotFound(_) => "not_found",
            Self::InvalidState(_) => "invalid_state",
            Self::Io(_) => "io",
            Self::Other(_) => "internal",
        }
    }
}
