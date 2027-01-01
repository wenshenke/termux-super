//! `AgentEvent`: everything the kernel reports to the UI (design 7.4), plus
//! the UI-facing message view (`UiMessage`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::message::{
    AssistantContent, AssistantDelta, StopReason, ThinkingLevel, ToolResultContent, Usage,
    UserContent,
};
use crate::tool::ToolResultPayload;

/// UI-facing projection of a session message (plus non-LLM divider entries).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiMessage {
    User {
        id: String,
        content: Vec<UserContent>,
        timestamp: i64,
    },
    Assistant {
        id: String,
        content: Vec<AssistantContent>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_reason: Option<StopReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        timestamp: i64,
    },
    ToolResult {
        id: String,
        tool_call_id: String,
        tool_name: String,
        content: Vec<ToolResultContent>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
        is_error: bool,
        timestamp: i64,
    },
    /// Minimal grey notice (tool activation, cwd change, ...).
    SystemNotice {
        id: String,
        text: String,
        timestamp: i64,
    },
    /// Position marker of a compaction in the visible branch.
    CompactionDivider {
        id: String,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens_before: Option<u64>,
        timestamp: i64,
    },
    /// Extension-injected visible message.
    Custom {
        id: String,
        custom_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Value>,
        timestamp: i64,
    },
}

/// Why a compaction started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompactionReason {
    Auto,
    Manual,
}

/// Severity of an extension toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

/// Kind of input requested from the human by an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UiPromptKind {
    Select,
    Confirm,
    Input,
}

/// One option of a `select` prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPromptOption {
    pub label: String,
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Non-fatal error scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorScope {
    Provider,
    Tool,
    Extension,
    Storage,
    Session,
}

/// Info about a branch switch point of the session tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    pub id: String,
    /// Short human readable preview of the node (first text snippet).
    pub preview: String,
    pub timestamp: i64,
}

/// Payload of an `AgentEvent` (the envelope with `seq` / `sessionId` /
/// `timestamp` is attached by the session boundary).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentEventPayload {
    AgentStart,
    AgentEnd {
        new_messages: Vec<UiMessage>,
    },
    TurnStart {
        turn_index: u32,
    },
    TurnEnd {
        turn_index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assistant_message: Option<UiMessage>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_results: Vec<UiMessage>,
    },
    MessageStart {
        message: UiMessage,
    },
    MessageEnd {
        message: UiMessage,
    },
    MessageUpdate {
        message: UiMessage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assistant_event: Option<AssistantDelta>,
    },
    ToolExecutionStart {
        tool_call_id: String,
        tool_name: String,
        args: Value,
    },
    ToolExecutionUpdate {
        tool_call_id: String,
        tool_name: String,
        partial_result: Value,
    },
    ToolExecutionEnd {
        tool_call_id: String,
        tool_name: String,
        result: ToolResultPayload,
    },
    CompactionStart {
        reason: CompactionReason,
    },
    CompactionEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens_before: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens_after: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    QueueChanged {
        steering: Vec<String>,
        follow_up: Vec<String>,
    },
    ModelChanged {
        provider: String,
        model_id: String,
    },
    ThinkingLevelChanged {
        level: ThinkingLevel,
    },
    ActiveToolsChanged {
        active_tools: Vec<String>,
    },
    SessionChanged {
        session_id: String,
        session_file_path: Option<String>,
        name: Option<String>,
    },
    TreeChanged {
        leaf_id: String,
        branches: Vec<BranchInfo>,
    },
    ExtensionUiNotice {
        source: String,
        text: String,
        level: NoticeLevel,
    },
    ExtensionStatusChanged {
        key: String,
        text: String,
        extension_name: String,
    },
    UiPromptRequest {
        prompt_id: String,
        kind: UiPromptKind,
        title: String,
        options: Vec<UiPromptOption>,
        timeout_ms: Option<u64>,
    },
    Error {
        scope: ErrorScope,
        message: String,
    },
}

impl AgentEventPayload {
    /// Wire name (camelCase variant name).
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::AgentStart => "agentStart",
            Self::AgentEnd { .. } => "agentEnd",
            Self::TurnStart { .. } => "turnStart",
            Self::TurnEnd { .. } => "turnEnd",
            Self::MessageStart { .. } => "messageStart",
            Self::MessageEnd { .. } => "messageEnd",
            Self::MessageUpdate { .. } => "messageUpdate",
            Self::ToolExecutionStart { .. } => "toolExecutionStart",
            Self::ToolExecutionUpdate { .. } => "toolExecutionUpdate",
            Self::ToolExecutionEnd { .. } => "toolExecutionEnd",
            Self::CompactionStart { .. } => "compactionStart",
            Self::CompactionEnd { .. } => "compactionEnd",
            Self::QueueChanged { .. } => "queueChanged",
            Self::ModelChanged { .. } => "modelChanged",
            Self::ThinkingLevelChanged { .. } => "thinkingLevelChanged",
            Self::ActiveToolsChanged { .. } => "activeToolsChanged",
            Self::SessionChanged { .. } => "sessionChanged",
            Self::TreeChanged { .. } => "treeChanged",
            Self::ExtensionUiNotice { .. } => "extensionUiNotice",
            Self::ExtensionStatusChanged { .. } => "extensionStatusChanged",
            Self::UiPromptRequest { .. } => "uiPromptRequest",
            Self::Error { .. } => "error",
        }
    }
}

/// Envelope attached to every event the UI receives (design 7.2 / 7.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentEvent {
    /// Monotonically increasing per-session sequence number (starts at 1).
    pub seq: u64,
    pub session_id: String,
    /// Milliseconds since Unix epoch.
    pub timestamp: i64,
    pub payload: AgentEventPayload,
}
