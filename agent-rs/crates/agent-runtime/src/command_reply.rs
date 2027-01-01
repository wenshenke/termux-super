//! Command reply envelope used by both the in-process handle and the RPC
//! server. Serialized to JSON for JNI / JSON-RPC consumers.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Structured command failure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReplyError {
    /// Stable machine-readable code (e.g. `not_found`, `busy`, `invalid_state`).
    pub code: String,
    /// Human readable message.
    pub message: String,
    /// Optional remediation hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Reply to one [`agent_protocol::AgentCommand`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommandReply {
    /// Whether the command succeeded.
    pub ok: bool,
    /// Command-specific payload (an empty object `{}` when there is no data).
    pub data: Value,
    /// Failure detail when `ok` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ReplyError>,
}

impl CommandReply {
    /// Success with the given payload.
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }

    /// Success with an empty payload.
    pub fn ok_empty() -> Self {
        Self::ok(json!({}))
    }

    /// Failure with a code and message.
    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: Value::Null,
            error: Some(ReplyError {
                code: code.into(),
                message: message.into(),
                hint: None,
            }),
        }
    }

    /// Failure with a remediation hint.
    pub fn err_hint(
        code: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            ok: false,
            data: Value::Null,
            error: Some(ReplyError {
                code: code.into(),
                message: message.into(),
                hint: Some(hint.into()),
            }),
        }
    }

    /// Convenience: attach an optional hint to an existing error reply.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        if let Some(err) = self.error.as_mut() {
            err.hint = Some(hint.into());
        }
        self
    }
}
