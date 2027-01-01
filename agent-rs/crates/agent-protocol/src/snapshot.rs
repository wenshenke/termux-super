//! `SessionSnapshot`: the read-only state handed to a (re)connecting UI
//! (design 7.2 / 7.5).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::event::{BranchInfo, UiMessage};
use crate::message::{ThinkingLevel, Usage};
use crate::tool::ToolDeclaration;

/// What the agent is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    #[default]
    Idle,
    Streaming,
    ExecutingTools,
    Compacting,
}

/// Token statistics shown in the header (latest model usage + estimate).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_usage: Option<Usage>,
    /// Estimated tokens currently occupying the context window.
    pub context_tokens: u64,
    /// Context window of the current model.
    pub context_window: u32,
    /// `context_tokens / context_window`, clamped to 0..=1 (0 when window unknown).
    pub context_ratio: f32,
    /// Cumulative input+output tokens reported for this session.
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
}

/// Full read-only snapshot of the current session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file_path: Option<String>,
    pub cwd: String,
    pub leaf_id: String,
    /// Branch switch points on the current leaf's ancestor chain.
    #[serde(default)]
    pub branch_options: Vec<BranchInfo>,
    pub provider: String,
    pub model_id: String,
    pub thinking_level: ThinkingLevel,
    #[serde(default)]
    pub active_tool_names: Vec<String>,
    pub registered_tool_count: usize,
    pub run_state: RunState,
    /// Visible message stream of the current branch, including compaction dividers.
    #[serde(default)]
    pub messages: Vec<UiMessage>,
    /// Unconsumed steering queue previews.
    #[serde(default)]
    pub steering_queue: Vec<String>,
    /// Unconsumed follow-up queue previews.
    #[serde(default)]
    pub follow_up_queue: Vec<String>,
    pub usage: UsageSummary,
    /// Status key/text pairs set by extensions via `ui_set_status`.
    #[serde(default)]
    pub extension_statuses: std::collections::BTreeMap<String, String>,
    /// Highest `seq` emitted at the moment this snapshot was produced. A UI
    /// that subscribed before requesting the snapshot applies only events
    /// with `seq > last_event_seq` on top of it.
    pub last_event_seq: u64,
}

/// Entry of the session list returned for `ListSessions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIndexEntry {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub file_path: String,
    pub cwd: String,
    pub created_at: i64,
    pub modified_at: i64,
    pub message_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// Metadata about a registered tool (reply for `ListRegisteredTools`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredToolInfo {
    pub declaration: ToolDeclaration,
    pub is_active: bool,
}

/// Reply payload for `ListSessions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListReply {
    pub sessions: Vec<SessionIndexEntry>,
    pub total: usize,
}

/// Reply payload for `ForkSession` / `ResumeSession` / `NewSession`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSwitchedReply {
    pub session_id: String,
    pub session_file_path: String,
}

/// Generic JSON reply wrapper for commands whose result is a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandReply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
