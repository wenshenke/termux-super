//! Tool declaration schema (the data half of a tool; the behaviour half lives
//! in `agent-core` as the `Tool` trait).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::message::ToolResultContent;

/// How a tool is exposed to the model. See design 6.3.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolExposure {
    /// Always active, cannot be turned off; never needs `tool_search`.
    Core,
    /// Active by default, may be turned off and re-discovered via `tool_search`.
    Active,
    /// Registered but inactive by default; discoverable through `tool_search`.
    Deferred,
    /// Internal only: neither searchable nor activatable.
    Hidden,
}

/// Whether a tool batch may run in parallel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    Parallel,
    Sequential,
}

impl Default for ExecutionMode {
    fn default() -> Self {
        Self::Parallel
    }
}

/// Complete declaration of a model-callable tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDeclaration {
    pub name: String,
    /// Human friendly label (shown in tool management UI).
    pub label: String,
    /// Full description shown to the model when the tool is active.
    pub description: String,
    /// One-line summary injected into the `<tools>` prompt section while active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_snippet: Option<String>,
    /// Short rules injected into `<rules>` while active. Every guideline MUST
    /// start with / mention the tool's own name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_guidelines: Vec<String>,
    /// JSON Schema (object) describing the tool parameters.
    pub parameters: Value,
    pub exposure: ToolExposure,
    pub default_active: bool,
    #[serde(default)]
    pub execution_mode: ExecutionMode,
    /// Name of the extension that registered the tool (`None` for kernel tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ToolDeclaration {
    /// Whether this tool is part of the default active set of a new session.
    pub fn is_active_by_default(&self) -> bool {
        match self.exposure {
            ToolExposure::Core => true,
            ToolExposure::Active => true,
            ToolExposure::Deferred => self.default_active,
            ToolExposure::Hidden => false,
        }
    }

    /// Whether `tool_search` may return / activate this tool.
    pub fn is_discoverable(&self) -> bool {
        !matches!(self.exposure, ToolExposure::Hidden | ToolExposure::Core)
    }

    /// Whether `set_active_tools` may turn this tool on.
    pub fn is_activatable(&self) -> bool {
        !matches!(self.exposure, ToolExposure::Hidden)
    }
}

/// Result of one tool execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultPayload {
    /// Content fed back to the model.
    pub content: Vec<ToolResultContent>,
    /// Structured data for the UI tool card. Never sent to the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    pub is_error: bool,
    /// When true the agent loop must not continue just because of this result.
    #[serde(default)]
    pub terminate: bool,
}

impl ToolResultPayload {
    /// Convenience constructor for a plain text, non-error result.
    pub fn text(text: impl Into<String>, details: Option<Value>) -> Self {
        Self {
            content: vec![ToolResultContent::text(text)],
            details,
            is_error: false,
            terminate: false,
        }
    }

    /// Convenience constructor for a plain text error result.
    pub fn error(text: impl Into<String>, details: Option<Value>) -> Self {
        Self {
            content: vec![ToolResultContent::text(text)],
            details,
            is_error: true,
            terminate: false,
        }
    }

    /// Concatenated text blocks.
    pub fn text_of(&self) -> String {
        let mut out = String::new();
        for c in &self.content {
            if let ToolResultContent::Text { text } = c {
                out.push_str(text);
            }
        }
        out
    }
}
