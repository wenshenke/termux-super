//! Error types returned by the extension host.

use thiserror::Error;

/// Error surfaced while registering, initializing or dispatching an extension.
#[derive(Debug, Error)]
pub enum ExtensionError {
    /// A tool / command registration failed (duplicate name, empty name, ...).
    #[error("registration failed: {0}")]
    Registration(String),

    /// The extension itself reported an initialization failure.
    #[error("extension '{0}' failed to initialize: {1}")]
    Init(String, String),

    /// A hook handler failed at runtime.
    #[error("extension hook error: {0}")]
    Hook(String),

    /// An external subprocess extension could not be started / reached.
    #[error("external extension '{0}': {1}")]
    External(String, String),

    /// Any other host-side failure.
    #[error("{0}")]
    Other(String),
}

impl ExtensionError {
    /// Convenience constructor for a registration error.
    pub fn registration(message: impl Into<String>) -> Self {
        Self::Registration(message.into())
    }

    /// Convenience constructor for an init error tied to one extension.
    pub fn init(extension: &str, message: impl Into<String>) -> Self {
        Self::Init(extension.to_string(), message.into())
    }

    /// Convenience constructor for a hook error.
    pub fn hook(message: impl Into<String>) -> Self {
        Self::Hook(message.into())
    }
}

/// Result alias used across the extension host.
pub type ExtensionResult<T = ()> = Result<T, ExtensionError>;
