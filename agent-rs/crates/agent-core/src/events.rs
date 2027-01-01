//! Internal helpers projecting [`AgentMessage`]s into the UI-facing
//! [`UiMessage`] view carried by `AgentEvent` payloads.

use uuid::Uuid;

use agent_protocol::{AgentMessage, UiMessage};

/// Project a message with a freshly generated stable UI id.
pub fn to_ui(message: &AgentMessage) -> UiMessage {
    to_ui_id(message, &Uuid::new_v4().to_string())
}

/// Project a message with a caller-provided stable id (reused across
/// `message_start` / `message_update` / `message_end` for the same message).
pub fn to_ui_id(message: &AgentMessage, id: &str) -> UiMessage {
    match message {
        AgentMessage::User { content, timestamp } => UiMessage::User {
            id: id.to_string(),
            content: content.clone(),
            timestamp: *timestamp,
        },
        AgentMessage::Assistant {
            content,
            stop_reason,
            error_message,
            usage,
            provider,
            model,
            timestamp,
            ..
        } => UiMessage::Assistant {
            id: id.to_string(),
            content: content.clone(),
            stop_reason: *stop_reason,
            error_message: error_message.clone(),
            usage: *usage,
            provider: provider.clone(),
            model: model.clone(),
            timestamp: *timestamp,
        },
        AgentMessage::ToolResult {
            tool_call_id,
            tool_name,
            content,
            details,
            is_error,
            timestamp,
        } => UiMessage::ToolResult {
            id: id.to_string(),
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
            content: content.clone(),
            details: details.clone(),
            is_error: *is_error,
            timestamp: *timestamp,
        },
        AgentMessage::System {
            content, timestamp, ..
        } => UiMessage::SystemNotice {
            id: id.to_string(),
            text: content.clone(),
            timestamp: *timestamp,
        },
        AgentMessage::Custom {
            custom_type,
            content,
            details,
            timestamp,
            ..
        } => UiMessage::Custom {
            id: id.to_string(),
            custom_type: custom_type.clone(),
            content: content.clone(),
            details: details.clone(),
            timestamp: *timestamp,
        },
    }
}
