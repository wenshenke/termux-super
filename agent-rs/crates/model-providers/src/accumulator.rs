//! Tool-call argument accumulator.
//!
//! Streams interleave multiple tool calls: OpenAI identifies them by
//! `tool_calls[i].index`, Anthropic by content block index, the Responses API
//! by `output_index`. The accumulator keeps one buffer per slot and, when the
//! slot closes, parses the accumulated JSON:
//!
//! * valid JSON object → the canonical (re-serialized) JSON string is kept as
//!   `arguments_json`, the raw provider string is retained in `raw_arguments`;
//! * malformed JSON → the raw string is kept verbatim (no panic, no guessing),
//!   and the execution layer reports a tool-argument parse error to the model.

use std::collections::BTreeMap;

use agent_protocol::AssistantContent;
use serde_json::Value;

#[derive(Debug, Clone)]
struct Slot {
    id: String,
    name: String,
    args: String,
    ended: bool,
}

/// Per-slot tool-call buffer, keyed by the provider-side slot index.
#[derive(Debug, Default)]
pub struct ToolCallAccumulator {
    slots: BTreeMap<usize, Slot>,
}

impl ToolCallAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open a slot (or update the id/name of an already-open one).
    pub fn start(&mut self, index: usize, id: impl Into<String>, name: impl Into<String>) {
        let slot = self.slots.entry(index).or_insert(Slot {
            id: String::new(),
            name: String::new(),
            args: String::new(),
            ended: false,
        });
        let id = id.into();
        let name = name.into();
        if !id.is_empty() {
            slot.id = id;
        }
        if !name.is_empty() {
            slot.name = name;
        }
    }

    /// Replace the argument buffer with the full final string (used by
    /// protocols whose `done` event carries the complete arguments).
    pub fn set_full(&mut self, index: usize, full: &str) {
        let slot = self.slots.entry(index).or_insert(Slot {
            id: String::new(),
            name: String::new(),
            args: String::new(),
            ended: false,
        });
        slot.args = full.to_string();
    }

    /// Append a raw JSON fragment to a slot's argument buffer.
    pub fn push(&mut self, index: usize, fragment: &str) {
        if fragment.is_empty() {
            return;
        }
        let slot = self.slots.entry(index).or_insert(Slot {
            id: String::new(),
            name: String::new(),
            args: String::new(),
            ended: false,
        });
        slot.args.push_str(fragment);
    }

    /// Mark a slot as closed.
    pub fn end(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(&index) {
            slot.ended = true;
        }
    }

    /// Finalize every slot, in index order, into assistant content blocks.
    pub fn into_content(self) -> Vec<AssistantContent> {
        self.slots
            .into_iter()
            .map(|(index, slot)| finalize_slot(index, slot))
            .collect()
    }

    /// Number of open slots.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Whether a slot with this index already exists.
    pub fn has(&self, index: usize) -> bool {
        self.slots.contains_key(&index)
    }

    /// All slot indices in ascending order.
    pub fn indices(&self) -> Vec<usize> {
        self.slots.keys().copied().collect()
    }

    /// Snapshot of the id/name currently recorded for a slot.
    pub fn start_info(&self, index: usize) -> SlotInfo {
        self.slots
            .get(&index)
            .map(|s| SlotInfo {
                id: s.id.clone(),
                name: s.name.clone(),
            })
            .unwrap_or_default()
    }
}

/// Id/name snapshot used when emitting a `ToolCallStart` delta.
#[derive(Debug, Clone, Default)]
pub struct SlotInfo {
    pub id: String,
    pub name: String,
}

fn finalize_slot(_index: usize, slot: Slot) -> AssistantContent {
    let raw = slot.args.trim().to_string();
    let raw = if raw.is_empty() {
        "{}".to_string()
    } else {
        raw
    };

    let arguments_json = match serde_json::from_str::<Value>(&raw) {
        Ok(value) if value.is_object() => {
            serde_json::to_string(&value).unwrap_or_else(|_| raw.clone())
        }
        // Non-object JSON or malformed text: keep the raw string verbatim; the
        // execution layer reports the argument parse error to the model.
        _ => raw.clone(),
    };

    AssistantContent::ToolCall {
        id: slot.id,
        name: slot.name,
        arguments_json,
        raw_arguments: Some(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaved_slots_assemble_in_index_order() {
        let mut acc = ToolCallAccumulator::new();
        acc.start(0, "call_0", "bash");
        acc.start(1, "call_1", "read");
        acc.push(0, "{\"command\": \"ls -l");
        acc.push(1, "{\"path\": \"/a");
        acc.push(0, "\"}");
        acc.push(1, "/b.txt\"}");
        acc.end(0);
        acc.end(1);

        let blocks = acc.into_content();
        assert_eq!(blocks.len(), 2);
        let AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            raw_arguments,
            ..
        } = &blocks[0]
        else {
            panic!("expected tool call");
        };
        assert_eq!(id, "call_0");
        assert_eq!(name, "bash");
        assert_eq!(arguments_json, "{\"command\":\"ls -l\"}");
        assert!(raw_arguments.is_some());
        let AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            ..
        } = &blocks[1]
        else {
            panic!("expected tool call");
        };
        assert_eq!(id, "call_1");
        assert_eq!(name, "read");
        assert_eq!(arguments_json, "{\"path\":\"/a/b.txt\"}");
    }

    #[test]
    fn malformed_json_does_not_panic_and_keeps_raw() {
        let mut acc = ToolCallAccumulator::new();
        acc.start(3, "call_x", "write");
        acc.push(3, "{\"path\": \"/f\", \"content\": \"半截");
        acc.end(3);
        let blocks = acc.into_content();
        let AssistantContent::ToolCall {
            arguments_json,
            raw_arguments,
            ..
        } = &blocks[0]
        else {
            panic!();
        };
        assert!(arguments_json.starts_with("{\"path\""));
        assert!(raw_arguments.as_deref() == Some(arguments_json.as_str()));
    }

    #[test]
    fn empty_arguments_become_empty_object() {
        let mut acc = ToolCallAccumulator::new();
        acc.start(0, "c", "noop");
        acc.end(0);
        let blocks = acc.into_content();
        let AssistantContent::ToolCall { arguments_json, .. } = &blocks[0] else {
            panic!();
        };
        assert_eq!(arguments_json, "{}");
    }
}
