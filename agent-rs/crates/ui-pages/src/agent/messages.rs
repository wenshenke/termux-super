//! The message-stream row model for the Agent page.
//!
//! Rows are the UI projection of [`UiMessage`] plus the non-LLM divider
//! entries (compaction markers, extension notices). Assistant rows keep their
//! raw text and thinking buffers so streaming deltas can be appended
//! incrementally, and a parsed [`MarkdownDoc`] is rebuilt whenever the text
//! changes.

use agent_protocol::{AssistantContent, StopReason, UiMessage, Usage, UserContent};
use serde_json::Value;
use ui_core::{MarkdownDoc, TextSpan};

/// A row in the Agent message timeline.
#[derive(Clone, PartialEq, Debug)]
pub enum Row {
    /// User-authored message.
    User(UserRow),
    /// Assistant message (text, thinking, tool-call references).
    Assistant(AssistantRow),
    /// Tool execution card (inserted by `ToolExecutionStart`).
    ToolCard(crate::agent::toolcard::ToolCard),
    /// Minimal grey system / extension notice.
    SystemNotice(SystemRow),
    /// Compaction divider with an expandable summary.
    Compaction(CompactionRow),
    /// Extension-injected visible message.
    Custom(CustomRow),
}

/// User message row.
#[derive(Clone, PartialEq, Debug)]
pub struct UserRow {
    pub id: String,
    pub content: Vec<UserContent>,
    pub timestamp: i64,
}

/// Assistant message row.
#[derive(Clone, PartialEq, Debug)]
pub struct AssistantRow {
    pub id: String,
    pub content: Vec<AssistantContent>,
    /// Plain accumulated visible text (streaming buffer).
    pub text: String,
    /// Accumulated reasoning text.
    pub thinking: String,
    /// Parsed markdown of [`Self::text`].
    pub markdown: MarkdownDoc,
    pub stop_reason: Option<StopReason>,
    pub error: Option<String>,
    pub usage: Option<Usage>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub timestamp: i64,
    /// Whether the message has been finalized by `MessageEnd` / `Done`.
    pub done: bool,
}

/// Grey one-line notice row.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemRow {
    pub id: String,
    pub text: String,
    pub timestamp: i64,
}

/// Compaction divider row.
#[derive(Clone, PartialEq, Debug)]
pub struct CompactionRow {
    pub id: String,
    pub summary: String,
    pub tokens_before: Option<u64>,
    pub expanded: bool,
    pub timestamp: i64,
}

/// Custom extension message row.
#[derive(Clone, PartialEq, Debug)]
pub struct CustomRow {
    pub id: String,
    pub custom_type: String,
    pub content: Option<String>,
    pub details: Value,
    pub timestamp: i64,
}

impl Row {
    /// Stable row id.
    pub fn id(&self) -> &str {
        match self {
            Row::User(r) => &r.id,
            Row::Assistant(r) => &r.id,
            Row::ToolCard(c) => &c.id,
            Row::SystemNotice(r) => &r.id,
            Row::Compaction(r) => &r.id,
            Row::Custom(r) => &r.id,
        }
    }

    /// Project a protocol [`UiMessage`] into a row.
    pub fn from_ui_message(message: UiMessage) -> Row {
        match message {
            UiMessage::User {
                id,
                content,
                timestamp,
            } => Row::User(UserRow {
                id,
                content,
                timestamp,
            }),
            UiMessage::Assistant {
                id,
                content,
                stop_reason,
                error_message,
                usage,
                provider,
                model,
                timestamp,
            } => {
                let mut row = AssistantRow::new(id, timestamp);
                row.content = content.clone();
                row.stop_reason = stop_reason;
                row.error = error_message;
                row.usage = usage;
                row.provider = provider;
                row.model = model;
                row.done = true;
                row.rebuild_from_content();
                Row::Assistant(row)
            }
            UiMessage::ToolResult {
                id,
                tool_call_id,
                tool_name,
                content,
                details,
                is_error,
                timestamp,
            } => {
                let text: String = content
                    .iter()
                    .filter_map(|c| match c {
                        agent_protocol::ToolResultContent::Text { text } => Some(text.as_str()),
                        agent_protocol::ToolResultContent::Image { .. } => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut card = crate::agent::toolcard::ToolCard::start(
                    tool_call_id,
                    tool_name,
                    details.clone().unwrap_or(Value::Null),
                    timestamp,
                );
                card.finish(text, details.unwrap_or(Value::Null), is_error, timestamp);
                let _ = id;
                Row::ToolCard(card)
            }
            UiMessage::SystemNotice {
                id,
                text,
                timestamp,
            } => Row::SystemNotice(SystemRow {
                id,
                text,
                timestamp,
            }),
            UiMessage::CompactionDivider {
                id,
                summary,
                tokens_before,
                timestamp,
            } => Row::Compaction(CompactionRow {
                id,
                summary,
                tokens_before,
                expanded: false,
                timestamp,
            }),
            UiMessage::Custom {
                id,
                custom_type,
                content,
                details,
                timestamp,
            } => Row::Custom(CustomRow {
                id,
                custom_type,
                content,
                details: details.unwrap_or(Value::Null),
                timestamp,
            }),
        }
    }
}

impl AssistantRow {
    /// Create an empty assistant row.
    pub fn new(id: String, timestamp: i64) -> Self {
        AssistantRow {
            id,
            content: Vec::new(),
            text: String::new(),
            thinking: String::new(),
            markdown: MarkdownDoc::default(),
            stop_reason: None,
            error: None,
            usage: None,
            model: None,
            provider: None,
            timestamp,
            done: false,
        }
    }

    /// Append a streamed text delta and rebuild the markdown document.
    pub fn push_text_delta(&mut self, delta: &str) {
        self.text.push_str(delta);
        self.markdown = MarkdownDoc::parse(&self.text);
    }

    /// Append a streamed thinking delta.
    pub fn push_thinking_delta(&mut self, delta: &str) {
        self.thinking.push_str(delta);
    }

    /// Recompute the plain text and markdown from the stored content blocks.
    fn rebuild_from_content(&mut self) {
        let mut text = String::new();
        let mut thinking = String::new();
        for block in &self.content {
            match block {
                AssistantContent::Text { text: t } => text.push_str(t),
                AssistantContent::Thinking { thinking: t, .. } => thinking.push_str(t),
                AssistantContent::ToolCall { .. } => {}
            }
        }
        self.text = text;
        self.thinking = thinking;
        self.markdown = MarkdownDoc::parse(&self.text);
    }

    /// Whether the row currently has any visible text.
    pub fn has_text(&self) -> bool {
        !self.text.is_empty()
    }

    /// Whether the row has reasoning content.
    pub fn has_thinking(&self) -> bool {
        !self.thinking.is_empty()
    }
}

/// Convenience: concatenate the plain text of user content blocks for a row.
pub fn user_plain_text(content: &[UserContent]) -> String {
    content
        .iter()
        .filter_map(|c| match c {
            UserContent::Text { text } => Some(text.as_str()),
            UserContent::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Build the visible attachment chips for a user message (image previews show
/// their mime type / path).
pub fn user_attachments(content: &[UserContent]) -> Vec<TextSpan> {
    content
        .iter()
        .filter_map(|c| match c {
            UserContent::Image {
                path, mime_type, ..
            } => Some(TextSpan {
                text: path.clone().unwrap_or_else(|| mime_type.clone()),
                style: Default::default(),
            }),
            UserContent::Text { .. } => None,
        })
        .collect()
}
