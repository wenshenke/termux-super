//! Shared per-request stream accumulation state.
//!
//! Each protocol adapter feeds deltas into a [`RunContent`]; the client driver
//! turns the final state into a terminal `Done` message.

use tokio::sync::mpsc::Sender;

use agent_protocol::{AssistantContent, AssistantDelta, StopReason, Usage};

use crate::accumulator::ToolCallAccumulator;

/// Everything accumulated from one model response stream.
#[derive(Debug)]
pub struct RunContent {
    text: String,
    text_open: bool,
    text_blocks: Vec<AssistantContent>,

    thinking: String,
    thinking_open: bool,
    thinking_signature: Option<String>,
    thinking_blocks: Vec<AssistantContent>,

    pub tools: ToolCallAccumulator,
    pub usage: Usage,
    pub stop_reason: StopReason,
    /// True once any content (text fragment or tool call) has appeared. Used
    /// to decide whether a mid-stream failure is safely retryable.
    pub content_started: bool,
}

impl Default for RunContent {
    fn default() -> Self {
        Self::new()
    }
}

impl RunContent {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            text_open: false,
            text_blocks: Vec::new(),
            thinking: String::new(),
            thinking_open: false,
            thinking_signature: None,
            thinking_blocks: Vec::new(),
            tools: ToolCallAccumulator::new(),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            content_started: false,
        }
    }

    /// Append a plain-text fragment, opening the text block on first arrival.
    pub async fn push_text(&mut self, tx: &Sender<AssistantDelta>, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.content_started = true;
        if !self.text_open {
            self.text_open = true;
            let _ = tx.send(AssistantDelta::TextStart).await;
        }
        self.text.push_str(delta);
        let _ = tx
            .send(AssistantDelta::TextDelta {
                delta: delta.to_string(),
            })
            .await;
    }

    /// Append a reasoning/thinking fragment, opening the thinking block first.
    pub async fn push_thinking(&mut self, tx: &Sender<AssistantDelta>, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.content_started = true;
        if !self.thinking_open {
            self.thinking_open = true;
            let _ = tx.send(AssistantDelta::ThinkingStart).await;
        }
        self.thinking.push_str(delta);
        let _ = tx
            .send(AssistantDelta::ThinkingDelta {
                delta: delta.to_string(),
            })
            .await;
    }

    /// Attach an Anthropic thinking signature arriving in a later delta.
    pub fn set_signature(&mut self, signature: &str) {
        if !signature.is_empty() {
            self.thinking_signature = Some(signature.to_string());
        }
    }

    /// Close the current thinking block (if open) and stash it for the final message.
    pub async fn close_thinking(&mut self, tx: &Sender<AssistantDelta>) {
        if self.thinking_open {
            self.thinking_open = false;
            let _ = tx.send(AssistantDelta::ThinkingEnd).await;
            self.thinking_blocks.push(AssistantContent::Thinking {
                thinking: std::mem::take(&mut self.thinking),
                signature: self.thinking_signature.take(),
                redacted_data: None,
            });
        } else if !self.thinking.is_empty() {
            self.thinking_blocks.push(AssistantContent::Thinking {
                thinking: std::mem::take(&mut self.thinking),
                signature: self.thinking_signature.take(),
                redacted_data: None,
            });
        }
    }

    /// Close the current text block (if open) and stash it for the final message.
    pub async fn close_text(&mut self, tx: &Sender<AssistantDelta>) {
        if self.text_open {
            self.text_open = false;
            let _ = tx.send(AssistantDelta::TextEnd).await;
            self.text_blocks.push(AssistantContent::Text {
                text: std::mem::take(&mut self.text),
            });
        } else if !self.text.is_empty() {
            self.text_blocks.push(AssistantContent::Text {
                text: std::mem::take(&mut self.text),
            });
        }
    }

    /// Stash an opaque `redacted_thinking` block verbatim, first closing any
    /// open thinking block so appearance order is preserved.
    pub fn push_redacted_thinking(&mut self, data: &str) {
        self.flush_thinking_block();
        self.thinking_blocks.push(AssistantContent::Thinking {
            thinking: String::new(),
            signature: None,
            redacted_data: Some(data.to_string()),
        });
    }

    /// Assemble the final assistant content blocks in appearance order:
    /// thinking blocks, text blocks, then tool calls. Any still-open block is
    /// flushed without emitting deltas (the terminal path already sent the
    /// open/end deltas; this covers streams that end without a block boundary).
    pub fn finalize_blocks(mut self) -> Vec<AssistantContent> {
        self.flush_open();
        let mut blocks = self.thinking_blocks;
        blocks.extend(self.text_blocks);
        blocks.extend(self.tools.into_content());
        blocks
    }

    /// Push any open thinking/text block into its finalized list without sending
    /// deltas.
    fn flush_open(&mut self) {
        self.flush_thinking_block();
        if self.text_open || !self.text.is_empty() {
            self.text_open = false;
            self.text_blocks.push(AssistantContent::Text {
                text: std::mem::take(&mut self.text),
            });
        }
    }

    /// Close the open thinking block (if any) without emitting deltas.
    fn flush_thinking_block(&mut self) {
        if self.thinking_open || !self.thinking.is_empty() {
            self.thinking_open = false;
            self.thinking_blocks.push(AssistantContent::Thinking {
                thinking: std::mem::take(&mut self.thinking),
                signature: self.thinking_signature.take(),
                redacted_data: None,
            });
        }
    }

    /// True if at least one tool call slot is present.
    pub fn has_tool_calls(&self) -> bool {
        !self.tools.is_empty()
    }
}
