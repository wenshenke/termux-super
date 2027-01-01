//! Anthropic Messages API adapter (`/v1/messages`).
//!
//! Protocol details (design §5.2):
//! * `x-api-key` + `anthropic-version: 2023-06-01`; `max_tokens` is required;
//! * consecutive tool results are merged into a single `user` message content
//!   array (the adapter performs this grouping);
//! * thinking blocks carry a `signature`; `redacted_thinking` payloads are
//!   preserved verbatim;
//! * tool-use arguments stream as `partial_json_delta` fragments;
//! * usage arrives in `message_start` and is updated by `message_delta`;
//! * `thinking.budget_tokens` is clamped to `>= 1024` and `< max_tokens`.

use serde_json::{json, Value};
use tokio::sync::mpsc::Sender;

use agent_core::model::{ModelError, ModelErrorKind, ModelRequest, ResolvedModel};
use agent_protocol::{AssistantDelta, LlmContent, LlmMessage, LlmToolResultContent, StopReason};

use super::{effort, get_str, get_u64, join_url};
use crate::state::RunContent;

/// Default when neither the request nor the model definition supplies a cap.
const DEFAULT_MAX_TOKENS: u32 = 16384;
/// Anthropic's minimum thinking budget.
const MIN_BUDGET_TOKENS: u64 = 1024;
const MAX_BUDGET_TOKENS: u64 = 32768;

/// Build the Messages API request body.
pub fn build(model: &ResolvedModel, request: &ModelRequest) -> super::BuiltRequest {
    let max_tokens = request
        .max_tokens
        .filter(|&m| m > 0)
        .or_else(|| (model.max_tokens > 0).then_some(model.max_tokens))
        .unwrap_or(DEFAULT_MAX_TOKENS);

    let mut body = json!({
        "model": model.model_id,
        "max_tokens": max_tokens,
        "stream": true,
        "messages": build_messages(&request.messages),
    });

    if let Some(sys) = &request.system_prompt {
        if !sys.is_empty() {
            body["system"] = json!(sys);
        }
    }

    let tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": tool.parameters,
            })
        })
        .collect();
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }

    if effort(request.thinking_level).is_some() {
        let max = max_tokens as u64;
        let budget = (max.saturating_sub(1)).clamp(MIN_BUDGET_TOKENS, MAX_BUDGET_TOKENS);
        if budget < max {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
        }
    }

    let url = messages_url(&model.base_url);
    super::BuiltRequest { url, body }
}

/// Join the Anthropic base URL with the messages endpoint, never producing a
/// doubled `/v1/v1` segment when the caller already included `/v1`.
fn messages_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        join_url(base, "messages")
    } else {
        join_url(base, "/v1/messages")
    }
}

fn build_messages(messages: &[LlmMessage]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut pending_results: Vec<Value> = Vec::new();

    for msg in messages {
        match msg.role {
            agent_protocol::LlmRole::Tool => {
                for block in &msg.content {
                    if let LlmContent::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } = block
                    {
                        pending_results.push(json!({
                            "type": "tool_result",
                            "tool_use_id": tool_use_id,
                            "content": result_content_array(content),
                            "is_error": is_error,
                        }));
                    }
                }
            }
            agent_protocol::LlmRole::System => {
                flush_results(&mut out, &mut pending_results);
            }
            agent_protocol::LlmRole::User => {
                flush_results(&mut out, &mut pending_results);
                out.push(json!({
                    "role": "user",
                    "content": user_blocks(&msg.content),
                }));
            }
            agent_protocol::LlmRole::Assistant => {
                flush_results(&mut out, &mut pending_results);
                out.push(json!({
                    "role": "assistant",
                    "content": assistant_blocks(&msg.content),
                }));
            }
        }
    }
    flush_results(&mut out, &mut pending_results);
    out
}

fn flush_results(out: &mut Vec<Value>, pending: &mut Vec<Value>) {
    if !pending.is_empty() {
        out.push(json!({ "role": "user", "content": std::mem::take(pending) }));
    }
}

fn user_blocks(content: &[LlmContent]) -> Vec<Value> {
    content
        .iter()
        .filter_map(|block| match block {
            LlmContent::Text { text } => Some(json!({ "type": "text", "text": text })),
            LlmContent::Image {
                data_base64,
                mime_type,
            } => Some(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": mime_type,
                    "data": data_base64,
                },
            })),
            _ => None,
        })
        .collect()
}

fn assistant_blocks(content: &[LlmContent]) -> Vec<Value> {
    content
        .iter()
        .filter_map(|block| match block {
            LlmContent::Text { text } => Some(json!({ "type": "text", "text": text })),
            LlmContent::Thinking {
                thinking,
                signature,
            } => {
                let mut b = json!({ "type": "thinking", "thinking": thinking });
                if let Some(sig) = signature {
                    b["signature"] = json!(sig);
                }
                Some(b)
            }
            LlmContent::ToolUse { id, name, input } => Some(json!({
                "type": "tool_use",
                "id": id,
                "name": name,
                "input": input,
            })),
            _ => None,
        })
        .collect()
}

fn result_content_array(content: &[LlmToolResultContent]) -> Vec<Value> {
    content
        .iter()
        .map(|block| match block {
            LlmToolResultContent::Text { text } => json!({ "type": "text", "text": text }),
            LlmToolResultContent::Image {
                data_base64,
                mime_type,
            } => json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": mime_type,
                    "data": data_base64,
                },
            }),
        })
        .collect()
}

/// Process one Messages API SSE payload.
pub(crate) async fn process(
    state: &mut RunContent,
    value: &Value,
    tx: &Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    let event_type = get_str(value, "type").unwrap_or_default();

    match event_type.as_str() {
        "message_start" => {
            if let Some(usage) = value.pointer("/message/usage") {
                apply_usage(
                    state,
                    get_u64(usage, "input_tokens"),
                    get_u64(usage, "output_tokens"),
                    get_u64(usage, "cache_creation_input_tokens"),
                    get_u64(usage, "cache_read_input_tokens"),
                );
            }
        }
        "content_block_start" => {
            let index = get_u64(value, "index") as usize;
            let Some(block) = value.get("content_block") else {
                return Ok(());
            };
            match get_str(block, "type").as_deref() {
                Some("tool_use") => {
                    let id = get_str(block, "id").unwrap_or_default();
                    let name = get_str(block, "name").unwrap_or_default();
                    state.tools.start(index, id, name);
                    let start = state.tools.start_info(index);
                    let _ = tx
                        .send(AssistantDelta::ToolCallStart {
                            index,
                            id: start.id,
                            name: start.name,
                        })
                        .await;
                }
                Some("thinking") => {
                    if let Some(thinking) = get_str(block, "thinking") {
                        state.push_thinking(tx, &thinking).await;
                    }
                    if let Some(signature) = get_str(block, "signature") {
                        state.set_signature(&signature);
                    }
                }
                Some("redacted_thinking") => {
                    let data = get_str(block, "data").unwrap_or_default();
                    state.push_redacted_thinking(&data);
                }
                _ => {}
            }
        }
        "content_block_delta" => {
            let index = get_u64(value, "index") as usize;
            let Some(delta) = value.get("delta") else {
                return Ok(());
            };
            match get_str(delta, "type").as_deref() {
                Some("text_delta") => {
                    if let Some(text) = get_str(delta, "text") {
                        state.push_text(tx, &text).await;
                    }
                }
                Some("thinking_delta") => {
                    if let Some(thinking) = get_str(delta, "thinking") {
                        state.push_thinking(tx, &thinking).await;
                    }
                }
                Some("signature_delta") => {
                    if let Some(signature) = get_str(delta, "signature") {
                        state.set_signature(&signature);
                    }
                }
                Some("partial_json_delta") => {
                    if let Some(fragment) = get_str(delta, "partial_json") {
                        state.tools.push(index, &fragment);
                        let _ = tx
                            .send(AssistantDelta::ToolCallDelta {
                                index,
                                delta: fragment,
                            })
                            .await;
                    }
                }
                _ => {}
            }
        }
        "content_block_stop" => {
            let index = get_u64(value, "index") as usize;
            state.tools.end(index);
            let _ = tx.send(AssistantDelta::ToolCallEnd { index }).await;
        }
        "message_delta" => {
            if let Some(reason) = get_str(value, "stop_reason") {
                state.stop_reason = map_stop_reason(&reason);
            }
            if let Some(usage) = value.get("usage") {
                let output = get_u64(usage, "output_tokens");
                if output > 0 {
                    state.usage.output_tokens = output;
                }
            }
        }
        "error" => {
            let message = get_str(value, "message")
                .or_else(|| super::pointer_str(value, "/error/message"))
                .unwrap_or_else(|| "anthropic returned an error event".to_string());
            return Err(ModelError::new(ModelErrorKind::Server, message));
        }
        _ => {
            // message_stop and unknown event types are ignored.
        }
    }

    Ok(())
}

fn apply_usage(state: &mut RunContent, input: u64, output: u64, cache_write: u64, cache_read: u64) {
    state.usage.input_tokens = input;
    state.usage.output_tokens = output;
    state.usage.cache_write_tokens = (cache_write > 0).then_some(cache_write);
    state.usage.cache_read_tokens = (cache_read > 0).then_some(cache_read);
}

fn map_stop_reason(reason: &str) -> StopReason {
    match reason {
        "end_turn" | "stop_sequence" => StopReason::Stop,
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::Length,
        _ => StopReason::Stop,
    }
}
