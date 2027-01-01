//! JSONL session-tree entry model (design 4.8).
//!
//! Every non-header line is one JSON record with the common fields
//! `type`, `id`, `parentId`, `timestamp`, plus the body fields of the entry
//! kind. Unknown `type` values are skipped by the reader (forward compatible).

use serde_json::Value;

use agent_protocol::now_ms;
use agent_protocol::{AgentMessage, ThinkingLevel};

/// Short node id: first 8 hex chars of a UUID v4.
pub fn new_entry_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// One session-tree node (design 4.8 entry table).
#[derive(Debug, Clone, PartialEq)]
pub enum EntryBody {
    /// A persisted [`AgentMessage`] (user / assistant / toolResult / custom).
    Message { message: AgentMessage },
    /// Provider / model switched mid-session (state metadata only).
    ModelChange { provider: String, model: String },
    /// Thinking level adjusted (state metadata only).
    ThinkingLevelChange { level: ThinkingLevel },
    /// Active tool set changed (state metadata only).
    ActiveToolsChange { active_tools: Vec<String> },
    /// Non-destructive compaction marker: ancestors are replaced by the summary.
    Compaction {
        summary: String,
        first_kept_entry_id: String,
        tokens_before: u64,
    },
    /// Summary saved when leaving a branch; injected when the branch is revisited.
    BranchSummary { summary: String, from_id: String },
    /// Bookmark label attached to another node.
    Label { target_id: String, label: String },
    /// Extension-private persisted state (e.g. browser tab id, terminal session id).
    Custom { custom_type: String, data: Value },
    /// Extension-produced visible message.
    CustomMessage {
        custom_type: String,
        content: Option<String>,
        display: bool,
        details: Option<Value>,
    },
    /// Session display name / pinned flag.
    SessionInfo {
        name: Option<String>,
        pinned: Option<bool>,
    },
}

impl EntryBody {
    /// Wire `type` tag (design 4.8 table).
    pub fn type_tag(&self) -> &'static str {
        match self {
            Self::Message { .. } => "message",
            Self::ModelChange { .. } => "model_change",
            Self::ThinkingLevelChange { .. } => "thinking_level_change",
            Self::ActiveToolsChange { .. } => "active_tools_change",
            Self::Compaction { .. } => "compaction",
            Self::BranchSummary { .. } => "branch_summary",
            Self::Label { .. } => "label",
            Self::Custom { .. } => "custom",
            Self::CustomMessage { .. } => "custom_message",
            Self::SessionInfo { .. } => "session_info",
        }
    }
}

/// A parsed JSONL entry with its common header fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Short node id (unique within the file).
    pub id: String,
    /// Parent node id; `None` for the first node after the header.
    pub parent_id: Option<String>,
    /// Milliseconds since Unix epoch.
    pub timestamp: i64,
    /// Kind-specific body.
    pub body: EntryBody,
}

impl Entry {
    /// Build a new entry chained to `parent_id`.
    pub fn new(body: EntryBody, parent_id: Option<String>) -> Self {
        Self {
            id: new_entry_id(),
            parent_id,
            timestamp: now_ms(),
            body,
        }
    }

    /// Serialize to a JSON object (one JSONL line).
    pub fn to_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        let mut ins = |key: &str, value: Value| {
            map.insert(key.to_string(), value);
        };
        ins("type", Value::String(self.body.type_tag().to_string()));
        ins("id", Value::String(self.id.clone()));
        if let Some(parent) = &self.parent_id {
            ins("parentId", Value::String(parent.clone()));
        }
        ins("timestamp", Value::from(self.timestamp));

        match &self.body {
            EntryBody::Message { message } => {
                ins(
                    "message",
                    serde_json::to_value(message).unwrap_or(Value::Null),
                );
            }
            EntryBody::ModelChange { provider, model } => {
                ins("provider", Value::String(provider.clone()));
                ins("model", Value::String(model.clone()));
            }
            EntryBody::ThinkingLevelChange { level } => {
                ins("level", Value::String(level.as_str().to_string()));
            }
            EntryBody::ActiveToolsChange { active_tools } => {
                ins(
                    "activeTools",
                    Value::Array(
                        active_tools
                            .iter()
                            .map(|t| Value::String(t.clone()))
                            .collect(),
                    ),
                );
            }
            EntryBody::Compaction {
                summary,
                first_kept_entry_id,
                tokens_before,
            } => {
                ins("summary", Value::String(summary.clone()));
                ins(
                    "firstKeptEntryId",
                    Value::String(first_kept_entry_id.clone()),
                );
                ins("tokensBefore", Value::from(*tokens_before));
            }
            EntryBody::BranchSummary { summary, from_id } => {
                ins("summary", Value::String(summary.clone()));
                ins("fromId", Value::String(from_id.clone()));
            }
            EntryBody::Label { target_id, label } => {
                ins("targetId", Value::String(target_id.clone()));
                ins("label", Value::String(label.clone()));
            }
            EntryBody::Custom { custom_type, data } => {
                ins("customType", Value::String(custom_type.clone()));
                ins("data", data.clone());
            }
            EntryBody::CustomMessage {
                custom_type,
                content,
                display,
                details,
            } => {
                ins("customType", Value::String(custom_type.clone()));
                if let Some(content) = content {
                    ins("content", Value::String(content.clone()));
                }
                ins("display", Value::Bool(*display));
                if let Some(details) = details {
                    ins("details", details.clone());
                }
            }
            EntryBody::SessionInfo { name, pinned } => {
                if let Some(name) = name {
                    ins("name", Value::String(name.clone()));
                }
                if let Some(pinned) = pinned {
                    ins("pinned", Value::Bool(*pinned));
                }
            }
        }
        Value::Object(map)
    }

    /// Parse an entry from a JSON object. Returns `None` for unknown entry
    /// types or unreadable required fields (the reader skips such lines).
    pub fn from_value(v: &Value) -> Option<Self> {
        let ty = v.get("type")?.as_str()?;
        let id = v.get("id")?.as_str()?.to_string();
        let parent_id = v.get("parentId").and_then(|x| x.as_str()).map(String::from);
        let timestamp = v
            .get("timestamp")
            .and_then(|x| x.as_i64())
            .unwrap_or_else(now_ms);

        let str_field =
            |key: &str| -> Option<String> { v.get(key).and_then(|x| x.as_str()).map(String::from) };

        let body = match ty {
            "message" => EntryBody::Message {
                message: serde_json::from_value(v.get("message")?.clone()).ok()?,
            },
            "model_change" => EntryBody::ModelChange {
                provider: str_field("provider").unwrap_or_default(),
                model: str_field("model").unwrap_or_default(),
            },
            "thinking_level_change" => {
                let level = v
                    .get("level")
                    .and_then(|x| x.as_str())
                    .and_then(ThinkingLevel::parse)
                    .unwrap_or_default();
                EntryBody::ThinkingLevelChange { level }
            }
            "active_tools_change" => {
                let active_tools = v
                    .get("activeTools")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                EntryBody::ActiveToolsChange { active_tools }
            }
            "compaction" => EntryBody::Compaction {
                summary: str_field("summary").unwrap_or_default(),
                first_kept_entry_id: str_field("firstKeptEntryId").unwrap_or_default(),
                tokens_before: v.get("tokensBefore").and_then(|x| x.as_u64()).unwrap_or(0),
            },
            "branch_summary" => EntryBody::BranchSummary {
                summary: str_field("summary").unwrap_or_default(),
                from_id: str_field("fromId").unwrap_or_default(),
            },
            "label" => EntryBody::Label {
                target_id: str_field("targetId").unwrap_or_default(),
                label: str_field("label").unwrap_or_default(),
            },
            "custom" => EntryBody::Custom {
                custom_type: str_field("customType").unwrap_or_default(),
                data: v.get("data").cloned().unwrap_or(Value::Null),
            },
            "custom_message" => EntryBody::CustomMessage {
                custom_type: str_field("customType").unwrap_or_default(),
                content: str_field("content"),
                display: v.get("display").and_then(|x| x.as_bool()).unwrap_or(true),
                details: v.get("details").cloned(),
            },
            "session_info" => EntryBody::SessionInfo {
                name: str_field("name"),
                pinned: v.get("pinned").and_then(|x| x.as_bool()),
            },
            _ => return None,
        };

        Some(Self {
            id,
            parent_id,
            timestamp,
            body,
        })
    }
}

/// First line of a session file: session metadata header.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionHeader {
    /// Wire protocol / storage version.
    pub version: u32,
    /// Session id (also appears in the file name).
    pub session_id: String,
    /// Initial working directory.
    pub cwd: String,
    /// Creation time, milliseconds since Unix epoch.
    pub created_at: i64,
}

impl SessionHeader {
    pub fn new(session_id: String, cwd: String) -> Self {
        Self {
            version: 1,
            session_id,
            cwd,
            created_at: now_ms(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("type".into(), Value::String("session".into()));
        map.insert("version".into(), Value::from(self.version));
        map.insert("sessionId".into(), Value::String(self.session_id.clone()));
        map.insert("cwd".into(), Value::String(self.cwd.clone()));
        map.insert("createdAt".into(), Value::from(self.created_at));
        Value::Object(map)
    }

    pub fn from_value(v: &Value) -> Option<Self> {
        if v.get("type").and_then(|x| x.as_str()) != Some("session") {
            return None;
        }
        let session_id = v.get("sessionId")?.as_str()?.to_string();
        let cwd = v
            .get("cwd")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        let created_at = v
            .get("createdAt")
            .and_then(|x| x.as_i64())
            .unwrap_or_else(now_ms);
        Some(Self {
            version: v.get("version").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
            session_id,
            cwd,
            created_at,
        })
    }
}
