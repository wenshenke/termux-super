//! Incremental tool declarations (design 4.3.2 step 2 / 6.3.3).
//!
//! Compares the tool set already declared to the model against the currently
//! active set. When they differ, one runtime `System` message carrying
//! `tools_added` / `tools_removed` is inserted into the pending message list,
//! before any non-system message. Unchanged turns produce no message, so the
//! transcript prefix stays cache-friendly.

use std::collections::HashSet;

use agent_protocol::{AgentMessage, ToolDeclaration};

use crate::context::AgentContext;

/// Names already declared in the transcript's `System` declaration messages.
pub fn declared_names_from_transcript(messages: &[AgentMessage]) -> HashSet<String> {
    let mut declared: HashSet<String> = HashSet::new();
    for msg in messages {
        if let AgentMessage::System {
            tools_added,
            tools_removed,
            ..
        } = msg
        {
            for tool in tools_added {
                declared.insert(tool.name.clone());
            }
            for name in tools_removed {
                declared.remove(name);
            }
        }
    }
    declared
}

/// Compute the diff between the declared set and the active set.
///
/// `declared` is the running record of names already announced (seeded from
/// the transcript, or from the initial active set on a fresh run). On a
/// non-empty diff, the `System` message is appended to `pending` (inserted
/// before existing non-system messages) and `declared` is updated.
///
/// Returns `true` when a declaration message was produced.
pub fn declare_tool_changes(
    ctx: &AgentContext,
    pending: &mut Vec<AgentMessage>,
    declared: &mut HashSet<String>,
) -> bool {
    let actual: HashSet<String> = ctx.active_tool_names().into_iter().collect();
    let added: Vec<ToolDeclaration> = ctx
        .active_declarations()
        .into_iter()
        .filter(|d| !declared.contains(&d.name))
        .collect();
    let removed: Vec<String> = declared
        .iter()
        .filter(|name| !actual.contains(*name))
        .cloned()
        .collect();

    if added.is_empty() && removed.is_empty() {
        return false;
    }

    let added_names: Vec<&str> = added.iter().map(|d| d.name.as_str()).collect();
    let mut content = String::from("Active tool set changed");
    if !added_names.is_empty() {
        content.push_str(&format!(": added {}.", added_names.join(", ")));
    }
    if !removed.is_empty() {
        content.push_str(&format!(" removed {}.", removed.join(", ")));
    }

    let message = AgentMessage::System {
        content,
        tools_added: added.clone(),
        tools_removed: removed.clone(),
        timestamp: agent_protocol::now_ms(),
    };

    // Insert before the first non-system pending message.
    let insert_at = pending
        .iter()
        .position(|m| !matches!(m, AgentMessage::System { .. }))
        .unwrap_or(pending.len());
    pending.insert(insert_at, message);

    for d in &added {
        declared.insert(d.name.clone());
    }
    for name in &removed {
        declared.remove(name);
    }
    true
}
