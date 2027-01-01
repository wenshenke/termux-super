//! Structured bridge error: `{ code, message, hint }` (design 9.1).

use serde::{Deserialize, Serialize};

/// Error returned by every bridge method. Carries enough information for the
/// model (or UI) to understand and retry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeError {
    /// Stable machine-readable code, e.g. `not_connected`, `tab_not_found`, `timeout`.
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl BridgeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn unsupported(what: &str) -> Self {
        Self::new(
            "unsupported",
            format!("{what} is not supported by this host"),
        )
    }
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.hint {
            Some(h) => write!(f, "[{}] {} (hint: {})", self.code, self.message, h),
            None => write!(f, "[{}] {}", self.code, self.message),
        }
    }
}

impl std::error::Error for BridgeError {}
