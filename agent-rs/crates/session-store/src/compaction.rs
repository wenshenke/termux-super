//! Token estimation and compaction split planning (design 4.7).
//!
//! The LLM-generated summary text itself is produced by the runtime model
//! call; this crate only estimates tokens, chooses a non-destructive split
//! point that never tears apart a toolCall/toolResult pair, and builds the
//! compaction entry body that [`crate::session::SessionFile::append_compaction`]
//! persists. The original JSONL history is never rewritten (U14).

use std::collections::HashMap;

use agent_protocol::{AgentMessage, AssistantContent};

use crate::session::entry::EntryBody;

/// Rough token estimate for one message: text characters / 4, plus small
/// per-type weights for tool calls and results.
pub fn estimate_tokens(message: &AgentMessage) -> u64 {
    let text_chars = message.plain_text().chars().count() as u64;
    let base = text_chars / 4;
    match message {
        AgentMessage::Assistant { content, .. } => {
            let call_count = content
                .iter()
                .filter(|c| matches!(c, AssistantContent::ToolCall { .. }))
                .count();
            base + call_count as u64 * 15
        }
        AgentMessage::ToolResult { .. } => base + 5,
        AgentMessage::User { .. } | AgentMessage::System { .. } | AgentMessage::Custom { .. } => {
            base
        }
    }
}

/// Sum of [`estimate_tokens`] over a message slice.
pub fn estimate_context_tokens(messages: &[AgentMessage]) -> u64 {
    messages.iter().map(estimate_tokens).sum()
}

/// Result of choosing the compaction split point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionPlan {
    /// Index (into the input slice) of the first message kept verbatim.
    pub keep_from_index: usize,
    /// Number of messages kept verbatim.
    pub kept_count: usize,
    /// Number of messages folded into the summary.
    pub dropped_count: usize,
    /// Estimated tokens before compaction (whole input).
    pub tokens_before: u64,
    /// Estimated tokens in the kept window after adjustment.
    pub kept_tokens: u64,
}

/// Choose the split point: keep roughly the last `keep_recent_tokens` tokens
/// verbatim, adjusting the boundary so no toolCall/toolResult pair is split.
///
/// # Pairing rule
/// If a kept [`AgentMessage::ToolResult`] refers to a toolCall that landed in
/// the dropped region, the boundary moves back to include that call. Tool
/// calls without a result (crash recovery) are left to the conversion layer,
/// which synthesizes an error result in memory only (design 4.7).
pub fn plan_compaction(messages: &[AgentMessage], keep_recent_tokens: u64) -> CompactionPlan {
    let tokens_before = estimate_context_tokens(messages);
    if messages.is_empty() {
        return CompactionPlan {
            keep_from_index: 0,
            kept_count: 0,
            dropped_count: 0,
            tokens_before,
            kept_tokens: 0,
        };
    }

    // Map toolCall id → index of the assistant message carrying it.
    let call_pos: HashMap<&str, usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| match m {
            AgentMessage::Assistant { .. } => Some((i, m)),
            _ => None,
        })
        .flat_map(|(i, m)| m.tool_calls().into_iter().map(move |c| (c.id, i)))
        .collect();

    // Greedy: walk from the end, accumulating tokens until the next message
    // would overflow the recent budget.
    let mut kept_tokens = 0u64;
    let mut keep_from_index = messages.len();
    for (i, message) in messages.iter().enumerate().rev() {
        let t = estimate_tokens(message);
        if kept_tokens + t > keep_recent_tokens && kept_tokens > 0 {
            break;
        }
        kept_tokens += t;
        keep_from_index = i;
    }
    if keep_from_index == messages.len() {
        keep_from_index = 0;
    }

    // Pairing adjustment: pull a dropped call back into the kept window when
    // its result is kept.
    loop {
        let mut moved = false;
        for (idx, message) in messages.iter().enumerate() {
            if idx < keep_from_index {
                continue;
            }
            if let AgentMessage::ToolResult { tool_call_id, .. } = message {
                if let Some(&call_idx) = call_pos.get(tool_call_id.as_str()) {
                    if call_idx < keep_from_index {
                        keep_from_index = call_idx;
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }

    let kept: Vec<&AgentMessage> = messages.iter().skip(keep_from_index).collect();
    let kept_tokens = estimate_context_tokens(&kept.into_iter().cloned().collect::<Vec<_>>());

    CompactionPlan {
        keep_from_index,
        kept_count: messages.len() - keep_from_index,
        dropped_count: keep_from_index,
        tokens_before,
        kept_tokens,
    }
}

/// Build the compaction entry body (design 4.8 `compaction` type).
///
/// The summary text is supplied by the runtime after its model call; this
/// function only packages it with the split point metadata.
pub fn create_compaction_entry_body(
    summary: String,
    first_kept_entry_id: String,
    tokens_before: u64,
) -> EntryBody {
    EntryBody::Compaction {
        summary,
        first_kept_entry_id,
        tokens_before,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_protocol::{AssistantContent, ToolResultContent, UserContent};

    fn user(text: &str) -> AgentMessage {
        AgentMessage::user_text(text)
    }

    fn assistant_with_call(id: &str, name: &str) -> AgentMessage {
        AgentMessage::Assistant {
            content: vec![AssistantContent::ToolCall {
                id: id.to_string(),
                name: name.to_string(),
                arguments_json: "{}".to_string(),
                raw_arguments: None,
            }],
            api: None,
            provider: None,
            model: None,
            usage: None,
            stop_reason: None,
            error_message: None,
            timestamp: 0,
        }
    }

    fn result(id: &str, name: &str) -> AgentMessage {
        AgentMessage::ToolResult {
            tool_call_id: id.to_string(),
            tool_name: name.to_string(),
            content: vec![ToolResultContent::text("ok")],
            is_error: false,
            details: None,
            timestamp: 0,
        }
    }

    #[test]
    fn empty_context() {
        let plan = plan_compaction(&[], 20_000);
        assert_eq!(plan.keep_from_index, 0);
        assert_eq!(plan.kept_count, 0);
    }

    #[test]
    fn everything_fits_kept() {
        let messages = vec![user("a"), user("b"), user("c")];
        let plan = plan_compaction(&messages, 20_000);
        assert_eq!(plan.keep_from_index, 0);
        assert_eq!(plan.dropped_count, 0);
    }

    #[test]
    fn budget_keeps_recent_only() {
        let messages: Vec<_> = (0..20)
            .map(|i| user(&format!("message {i} {}", "x".repeat(100))))
            .collect();
        let plan = plan_compaction(&messages, 200);
        assert!(plan.keep_from_index > 0);
        assert!(plan.kept_count < messages.len());
    }

    #[test]
    fn pair_not_split_when_boundary_falls_between() {
        // Old messages, then a call, then its result at the tail.
        let mut messages: Vec<_> = (0..10)
            .map(|i| user(&format!("old {i} {}", "y".repeat(120))))
            .collect();
        messages.push(assistant_with_call("call-1", "bash"));
        messages.push(result("call-1", "bash"));

        // Tiny budget forces the boundary toward the end; the call must be
        // kept together with its result.
        let plan = plan_compaction(&messages, 60);
        let kept: Vec<&AgentMessage> = messages.iter().skip(plan.keep_from_index).collect();
        let has_call = kept
            .iter()
            .any(|m| matches!(m, AgentMessage::Assistant { .. }));
        let has_result = kept
            .iter()
            .any(|m| matches!(m, AgentMessage::ToolResult { .. }));
        assert_eq!(has_call, has_result);
        assert!(has_result, "the tail result must be kept");

        // Every kept result has a matching kept call.
        let kept_calls: Vec<&str> = kept
            .iter()
            .flat_map(|m| m.tool_calls().into_iter().map(|c| c.id))
            .collect();
        for m in &kept {
            if let AgentMessage::ToolResult { tool_call_id, .. } = m {
                assert!(kept_calls.contains(&tool_call_id.as_str()));
            }
        }
    }

    #[test]
    fn estimate_tokens_counts_text_and_calls() {
        let plain = user("hello world");
        assert!(estimate_tokens(&plain) > 0);
        let call = assistant_with_call("c", "bash");
        assert!(estimate_tokens(&call) > estimate_tokens(&plain));
        let _ = UserContent::Text {
            text: String::new(),
        };
    }
}
