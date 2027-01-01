//! Kernel message model (protocol independent), streaming deltas and helpers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tool::ToolDeclaration;

/// Milliseconds since the Unix epoch.
pub type Timestamp = i64;

/// Returns the current wall-clock time in milliseconds since the Unix epoch.
pub fn now_ms() -> Timestamp {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Reasoning / thinking effort level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThinkingLevel {
    #[default]
    Off,
    Low,
    Medium,
    High,
}

impl ThinkingLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// Why the assistant message stopped. Mirrors Pi's five stop reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
    Stop,
    ToolUse,
    Length,
    Error,
    Aborted,
}

/// A block of content authored by the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum UserContent {
    Text {
        text: String,
    },
    /// Image input. Either inline base64 or a local file path is present.
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data_base64: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        mime_type: String,
    },
}

impl UserContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            Self::Image { .. } => None,
        }
    }
}

/// A block of content authored by the assistant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AssistantContent {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        /// Anthropic thinking signature. Must be round-tripped verbatim when
        /// talking to Anthropic and stripped for every other provider.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
        /// Anthropic `redacted_thinking` opaque payload.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        redacted_data: Option<String>,
    },
    ToolCall {
        id: String,
        name: String,
        /// Raw JSON text of the tool arguments exactly as produced by the model.
        arguments_json: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_arguments: Option<String>,
    },
}

impl AssistantContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn text_of(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }
}

/// Content of a tool result as fed back to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolResultContent {
    Text {
        text: String,
    },
    Image {
        data_base64: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        mime_type: String,
    },
}

impl ToolResultContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// Token usage reported by a provider for one assistant message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Cache-hit input tokens (OpenAI `cached_tokens`, Anthropic `cache_read_input_tokens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    /// Anthropic `cache_creation_input_tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }
}

/// The protocol-independent message model used inside the kernel and stored in
/// the JSONL session tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "camelCase")]
pub enum AgentMessage {
    User {
        content: Vec<UserContent>,
        timestamp: Timestamp,
    },
    Assistant {
        content: Vec<AssistantContent>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        api: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_reason: Option<StopReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_message: Option<String>,
        timestamp: Timestamp,
    },
    ToolResult {
        tool_call_id: String,
        tool_name: String,
        content: Vec<ToolResultContent>,
        is_error: bool,
        /// Structured UI data for the tool card (`bash` exit code, screenshot
        /// path, diff hunks, ...). Never sent to the model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
        timestamp: Timestamp,
    },
    /// Runtime-only declaration message carrying incremental tool changes.
    System {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tools_added: Vec<ToolDeclaration>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tools_removed: Vec<String>,
        timestamp: Timestamp,
    },
    /// Message injected by an extension.
    Custom {
        custom_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        display: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
        timestamp: Timestamp,
    },
}

impl AgentMessage {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self::User {
            content: vec![UserContent::text(text)],
            timestamp: now_ms(),
        }
    }

    pub fn user(content: Vec<UserContent>) -> Self {
        Self::User {
            content,
            timestamp: now_ms(),
        }
    }

    pub fn role_str(&self) -> &'static str {
        match self {
            Self::User { .. } => "user",
            Self::Assistant { .. } => "assistant",
            Self::ToolResult { .. } => "toolResult",
            Self::System { .. } => "system",
            Self::Custom { .. } => "custom",
        }
    }

    pub fn timestamp(&self) -> Timestamp {
        match self {
            Self::User { timestamp, .. }
            | Self::Assistant { timestamp, .. }
            | Self::ToolResult { timestamp, .. }
            | Self::System { timestamp, .. }
            | Self::Custom { timestamp, .. } => *timestamp,
        }
    }

    /// Concatenated plain text of the message (text blocks only).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        match self {
            Self::User { content, .. } => {
                for c in content {
                    if let UserContent::Text { text } = c {
                        out.push_str(text);
                    }
                }
            }
            Self::Assistant { content, .. } => {
                for c in content {
                    if let AssistantContent::Text { text } = c {
                        out.push_str(text);
                    }
                }
            }
            Self::ToolResult { content, .. } => {
                for c in content {
                    if let ToolResultContent::Text { text } = c {
                        out.push_str(text);
                    }
                }
            }
            Self::System { content, .. } => out.push_str(content),
            Self::Custom { content, .. } => {
                if let Some(c) = content {
                    out.push_str(c);
                }
            }
        }
        out
    }

    /// Tool calls contained in an assistant message, in order of appearance.
    pub fn tool_calls(&self) -> Vec<ToolCallRef<'_>> {
        let mut calls = Vec::new();
        if let Self::Assistant { content, .. } = self {
            for c in content {
                if let AssistantContent::ToolCall {
                    id,
                    name,
                    arguments_json,
                    ..
                } = c
                {
                    calls.push(ToolCallRef {
                        id,
                        name,
                        arguments_json,
                    });
                }
            }
        }
        calls
    }
}

/// Borrowed view over a tool call embedded in an assistant message.
#[derive(Debug, Clone, Copy)]
pub struct ToolCallRef<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub arguments_json: &'a str,
}

/// Streaming event emitted by a [`model client`](../agent_core/model/trait.ModelClient.html)
/// (and forwarded to the UI inside `AgentEventPayload::MessageUpdate`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssistantDelta {
    Start,
    TextStart,
    TextDelta {
        delta: String,
    },
    TextEnd,
    ThinkingStart,
    ThinkingDelta {
        delta: String,
    },
    ThinkingEnd,
    ToolCallStart {
        /// Provider-side slot index (OpenAI `tool_calls[i].index`, Anthropic content block index).
        index: usize,
        id: String,
        name: String,
    },
    ToolCallDelta {
        index: usize,
        delta: String,
    },
    ToolCallEnd {
        index: usize,
    },
    /// Terminal event: the complete assistant message.
    Done {
        message: AgentMessage,
    },
    /// Terminal event: the stream failed.
    Error {
        message: String,
        #[serde(default)]
        retryable: bool,
    },
}

impl AssistantDelta {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Error { .. })
    }
}
