//! `AgentCommand`: every instruction the UI / CLI / JSON-RPC client can send
//! to the agent session boundary (design 7.3).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::message::ThinkingLevel;

/// Image attached to a prompt / steering message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachment {
    /// Inline base64 payload (without data-url prefix), if provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// Local file path, if provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub mime_type: String,
}

/// Which queue a queued message belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueKind {
    Steer,
    FollowUp,
}

/// Full command set (UI -> Agent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentCommand {
    /// Start a new user turn through `run_agent_loop`.
    Prompt {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// Deliver an interrupting steering message (delivered before the next model request).
    Steer {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
    },
    /// Queue a follow-up task consumed only when the agent would otherwise stop.
    FollowUp { text: String },
    /// Withdraw a queued message that has not been consumed yet.
    RemoveQueuedMessage { queue_kind: QueueKind, index: usize },
    /// Abort the running model stream and tool executions (kills bash process groups).
    Abort,
    /// Continue generation from the current context (`run_agent_loop_continue`).
    RetryContinue,
    /// Trigger context compaction.
    Compact {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
    },
    /// Switch the active model; recorded as a `model_change` session entry.
    SetModel { provider: String, model_id: String },
    /// Change the reasoning effort level.
    SetThinkingLevel { level: ThinkingLevel },
    /// Replace the active tool set (from the UI tool panel).
    SetActiveTools { names: Vec<String> },
    /// Ask for the full registered tool list (reply via oneshot, no model call).
    ListRegisteredTools,
    /// Create a new JSONL session and switch to it.
    NewSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// List historical sessions.
    ListSessions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
    },
    /// Open an existing JSONL session and restore its state.
    ResumeSession { session_file_path: String },
    /// Move the session leaf to another node of the session tree.
    NavigateTree { target_id: String, summarize: bool },
    /// Fork the current (or given) node into a brand-new session file.
    ForkSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_id: Option<String>,
    },
    /// Attach a bookmark label to a tree node.
    SetSessionLabel { id: String, label: String },
    /// Rename the current session.
    SetSessionName { name: String },
    /// Reply with the full `SessionSnapshot`.
    GetSnapshot,
    /// Answer a `UiPromptRequest` raised by an extension.
    RespondUiPrompt {
        prompt_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    /// User typed `/xxx ...`: resolve extension commands / prompt templates locally.
    ExecuteSlashCommand { raw_input: String },
    /// Change the session working directory.
    SetCwd { path: String },
}

impl AgentCommand {
    /// Wire name of the command (camelCase variant name), used by JSON-RPC.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Prompt { .. } => "prompt",
            Self::Steer { .. } => "steer",
            Self::FollowUp { .. } => "followUp",
            Self::RemoveQueuedMessage { .. } => "removeQueuedMessage",
            Self::Abort => "abort",
            Self::RetryContinue => "retryContinue",
            Self::Compact { .. } => "compact",
            Self::SetModel { .. } => "setModel",
            Self::SetThinkingLevel { .. } => "setThinkingLevel",
            Self::SetActiveTools { .. } => "setActiveTools",
            Self::ListRegisteredTools => "listRegisteredTools",
            Self::NewSession { .. } => "newSession",
            Self::ListSessions { .. } => "listSessions",
            Self::ResumeSession { .. } => "resumeSession",
            Self::NavigateTree { .. } => "navigateTree",
            Self::ForkSession { .. } => "forkSession",
            Self::SetSessionLabel { .. } => "setSessionLabel",
            Self::SetSessionName { .. } => "setSessionName",
            Self::GetSnapshot => "getSnapshot",
            Self::RespondUiPrompt { .. } => "respondUiPrompt",
            Self::ExecuteSlashCommand { .. } => "executeSlashCommand",
            Self::SetCwd { .. } => "setCwd",
        }
    }
}

impl From<ImageAttachment> for crate::message::UserContent {
    fn from(img: ImageAttachment) -> Self {
        crate::message::UserContent::Image {
            data_base64: img.data_base64,
            path: img.path,
            mime_type: img.mime_type,
        }
    }
}
