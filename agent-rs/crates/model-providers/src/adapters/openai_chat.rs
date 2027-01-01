//! OpenAI Chat Completions adapter (`/chat/completions`).
//!
//! Protocol details (design §5.2):
//! * Bearer auth; `stream: true` + `stream_options.include_usage`;
//! * tools are nested under `function`;
//! * `tool_calls[i]` deltas are dispatched by `index`;
//! * `reasoning_content` (DeepSeek-compatible) maps to thinking;
//! * `finish_reason` maps to the unified stop reason;
//! * usage carries `prompt_tokens_details.cached_tokens`.

use serde_json::{json, Value};
use tokio::sync::mpsc::Sender;

use agent_core::model::{ModelError, ModelRequest, ResolvedModel};
use agent_protocol::{AssistantDelta, LlmContent, LlmMessage, LlmToolResultContent, StopReason};

use super::{data_url, effort, get_str, get_u64, join_url, pointer_u64};
use crate::state::RunContent;

/// Build the chat-completions request body.
pub fn build(model: &ResolvedModel, request: &ModelRequest) -> super::BuiltRequest {
    let mut messages: Vec<Value> = Vec::new();

    if let Some(sys) = &request.system_prompt {
        if !sys.is_empty() {
            messages.push(json!({ "role": "system", "content": sys }));
        }
    }

    for msg in &request.messages {
        push_message(&mut messages, msg);
    }

    let tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                },
            })
        })
        .collect();

    let mut body = json!({
        "model": model.model_id,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    });

    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }

    let max_tokens = request.max_tokens.unwrap_or(model.max_tokens);
    if max_tokens > 0 {
        body["max_tokens"] = json!(max_tokens);
    }

    if let Some(effort) = effort(request.thinking_level) {
        body["reasoning_effort"] = json!(effort);
    }

    let url = join_url(&model.base_url, "/chat/completions");
    super::BuiltRequest { url, body }
}

fn push_message(messages: &mut Vec<Value>, msg: &LlmMessage) {
    match msg.role {
        agent_protocol::LlmRole::System => {
            let text = concatenate_text(&msg.content);
            if !text.is_empty() {
                messages.push(json!({ "role": "system", "content": text }));
            }
        }
        agent_protocol::LlmRole::User => {
            messages.push(json!({
                "role": "user",
                "content": user_content_array(&msg.content),
            }));
        }
        agent_protocol::LlmRole::Assistant => {
            let text = concatenate_text(&msg.content);
            let tool_calls: Vec<Value> = msg
                .content
                .iter()
                .filter_map(|block| match block {
                    LlmContent::ToolUse { id, name, input } => Some(json!({
                        "id": id,
                        "type": "function",
                        "function": { "name": name, "arguments": input.to_string() },
                    })),
                    _ => None,
                })
                .collect();

            let mut message = json!({ "role": "assistant" });
            if text.is_empty() {
                message["content"] = Value::Null;
            } else {
                message["content"] = json!(text);
            }
            if !tool_calls.is_empty() {
                message["tool_calls"] = json!(tool_calls);
            }
            messages.push(message);
        }
        agent_protocol::LlmRole::Tool => {
            for block in &msg.content {
                if let LlmContent::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } = block
                {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tool_use_id,
                        "content": result_text(content),
                    }));
                }
            }
        }
    }
}

fn concatenate_text(content: &[LlmContent]) -> String {
    let mut out = String::new();
    for block in content {
        if let LlmContent::Text { text } = block {
            out.push_str(text);
        }
    }
    out
}

fn user_content_array(content: &[LlmContent]) -> Vec<Value> {
    content
        .iter()
        .filter_map(|block| match block {
            LlmContent::Text { text } => Some(json!({ "type": "text", "text": text })),
            LlmContent::Image {
                data_base64,
                mime_type,
            } => Some(json!({
                "type": "image_url",
                "image_url": { "url": data_url(mime_type, data_base64) },
            })),
            _ => None,
        })
        .collect()
}

fn result_text(content: &[LlmToolResultContent]) -> String {
    let mut out = String::new();
    for block in content {
        if let LlmToolResultContent::Text { text } = block {
            out.push_str(text);
        }
    }
    out
}

/// Process one chat-completions SSE payload.
pub(crate) async fn process(
    state: &mut RunContent,
    value: &Value,
    tx: &Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    if let Some(usage) = value.get("usage") {
        state.usage.input_tokens = get_u64(usage, "prompt_tokens");
        state.usage.output_tokens = get_u64(usage, "completion_tokens");
        let cached = pointer_u64(usage, "/prompt_tokens_details/cached_tokens");
        state.usage.cache_read_tokens = (cached > 0).then_some(cached);
    }

    let Some(choice) = value
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
    else {
        return Ok(());
    };

    if let Some(delta) = choice.get("delta") {
        if let Some(content) = get_str(delta, "content") {
            state.push_text(tx, &content).await;
        }
        if let Some(reasoning) = get_str(delta, "reasoning_content") {
            state.push_thinking(tx, &reasoning).await;
        }
        if let Some(tool_calls) = delta.get("tool_calls").and_then(|t| t.as_array()) {
            for tc in tool_calls {
                let index = get_u64(tc, "index") as usize;
                let id = get_str(tc, "id").unwrap_or_default();
                let function = tc.get("function");
                let name = function
                    .and_then(|f| get_str(f, "name"))
                    .unwrap_or_default();
                let arguments = function.and_then(|f| get_str(f, "arguments"));

                let is_new = !state.tools.has(index);
                state.tools.start(index, id, name);
                if is_new {
                    let start = state.tools.start_info(index);
                    let _ = tx
                        .send(AssistantDelta::ToolCallStart {
                            index,
                            id: start.id,
                            name: start.name,
                        })
                        .await;
                }
                if let Some(args) = arguments {
                    state.tools.push(index, &args);
                    let _ = tx
                        .send(AssistantDelta::ToolCallDelta { index, delta: args })
                        .await;
                }
            }
        }
    }

    if let Some(finish) = get_str(choice, "finish_reason") {
        state.stop_reason = map_finish_reason(&finish);
        for index in state.tools.indices() {
            state.tools.end(index);
            let _ = tx.send(AssistantDelta::ToolCallEnd { index }).await;
        }
    }

    Ok(())
}

fn map_finish_reason(reason: &str) -> StopReason {
    match reason {
        "stop" => StopReason::Stop,
        "tool_calls" => StopReason::ToolUse,
        "length" => StopReason::Length,
        "content_filter" => StopReason::Error,
        _ => StopReason::Stop,
    }
}
