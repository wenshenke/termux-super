//! OpenAI Responses API adapter (`/responses`).
//!
//! Protocol details (design §5.2):
//! * Bearer auth; tools are flat (no nested `function`);
//! * the input array mixes `message`, `function_call` and
//!   `function_call_output` items;
//! * function-call arguments stream through
//!   `response.output_item.added` → `response.function_call_arguments.delta`
//!   / `.done` → `response.output_item.done`;
//! * `response.reasoning_summary_text.delta` maps to thinking;
//! * `status` `completed` / `incomplete` (`max_output_tokens`) / `failed`
//!   maps to the unified stop reason.

use serde_json::{json, Value};
use tokio::sync::mpsc::Sender;

use agent_core::model::{ModelError, ModelRequest, ResolvedModel};
use agent_protocol::{AssistantDelta, LlmContent, LlmMessage, LlmToolResultContent, StopReason};

use super::{data_url, effort, get_str, join_url, pointer_u64};
use crate::state::RunContent;

/// Build the Responses API request body.
pub fn build(model: &ResolvedModel, request: &ModelRequest) -> super::BuiltRequest {
    let mut input: Vec<Value> = Vec::new();
    for msg in &request.messages {
        push_message(&mut input, msg);
    }

    let tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
            })
        })
        .collect();

    let mut body = json!({
        "model": model.model_id,
        "input": input,
        "stream": true,
    });

    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }

    if let Some(sys) = &request.system_prompt {
        if !sys.is_empty() {
            body["instructions"] = json!(sys);
        }
    }

    let max_tokens = request.max_tokens.unwrap_or(model.max_tokens);
    if max_tokens > 0 {
        body["max_output_tokens"] = json!(max_tokens);
    }

    if let Some(effort) = effort(request.thinking_level) {
        body["reasoning"] = json!({ "effort": effort, "summary": "auto" });
    }

    let url = join_url(&model.base_url, "/responses");
    super::BuiltRequest { url, body }
}

fn push_message(input: &mut Vec<Value>, msg: &LlmMessage) {
    match msg.role {
        agent_protocol::LlmRole::User => {
            let content: Vec<Value> = msg
                .content
                .iter()
                .filter_map(|block| match block {
                    LlmContent::Text { text } => {
                        Some(json!({ "type": "input_text", "text": text }))
                    }
                    LlmContent::Image {
                        data_base64,
                        mime_type,
                    } => Some(json!({
                        "type": "input_image",
                        "image_url": data_url(mime_type, data_base64),
                    })),
                    _ => None,
                })
                .collect();
            input.push(json!({ "type": "message", "role": "user", "content": content }));
        }
        agent_protocol::LlmRole::Assistant => {
            let text: String = msg
                .content
                .iter()
                .filter_map(|block| match block {
                    LlmContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            if !text.is_empty() {
                input.push(json!({
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": text }],
                }));
            }
            for block in &msg.content {
                if let LlmContent::ToolUse {
                    id,
                    name,
                    input: args,
                } = block
                {
                    input.push(json!({
                        "type": "function_call",
                        "call_id": id,
                        "name": name,
                        "arguments": args.to_string(),
                    }));
                }
            }
        }
        agent_protocol::LlmRole::Tool => {
            for block in &msg.content {
                if let LlmContent::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } = block
                {
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": tool_use_id,
                        "output": result_text(content),
                    }));
                }
            }
        }
        agent_protocol::LlmRole::System => {
            // System prompt goes to `instructions`; a standalone system message
            // is folded in there as text if present.
            let text: String = msg
                .content
                .iter()
                .filter_map(|block| match block {
                    LlmContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            if !text.is_empty() {
                input.push(json!({ "role": "system", "content": text }));
            }
        }
    }
}

fn result_text(content: &[LlmToolResultContent]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            LlmToolResultContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Process one Responses-API SSE payload.
pub(crate) async fn process(
    state: &mut RunContent,
    value: &Value,
    tx: &Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    let event_type = get_str(value, "type").unwrap_or_default();

    match event_type.as_str() {
        "response.output_item.added" => {
            if let Some(item) = value.get("item") {
                if get_str(item, "type").as_deref() == Some("function_call") {
                    let index = pointer_u64(value, "/output_index") as usize;
                    let id = get_str(item, "call_id")
                        .or_else(|| get_str(item, "id"))
                        .unwrap_or_default();
                    let name = get_str(item, "name").unwrap_or_default();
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
            }
        }
        "response.function_call_arguments.delta" => {
            let index = pointer_u64(value, "/output_index") as usize;
            if let Some(delta) = get_str(value, "delta") {
                state.tools.push(index, &delta);
                let _ = tx
                    .send(AssistantDelta::ToolCallDelta { index, delta })
                    .await;
            }
        }
        "response.function_call_arguments.done" => {
            let index = pointer_u64(value, "/output_index") as usize;
            if let Some(arguments) = get_str(value, "arguments") {
                // The done event carries the full argument string; replace any
                // partial accumulation so a trailing fix-up wins.
                state.tools.set_full(index, &arguments);
            }
        }
        "response.output_item.done" => {
            if let Some(item) = value.get("item") {
                if get_str(item, "type").as_deref() == Some("function_call") {
                    let index = pointer_u64(value, "/output_index") as usize;
                    state.tools.end(index);
                    let _ = tx.send(AssistantDelta::ToolCallEnd { index }).await;
                }
            }
        }
        "response.reasoning_summary_text.delta" => {
            if let Some(delta) = get_str(value, "delta") {
                state.push_thinking(tx, &delta).await;
            }
        }
        "response.completed" => {
            if let Some(usage) = value
                .pointer("/response/usage")
                .or_else(|| value.get("usage"))
            {
                state.usage.input_tokens = pointer_u64(usage, "/input_tokens");
                state.usage.output_tokens = pointer_u64(usage, "/output_tokens");
                let cached = pointer_u64(usage, "/input_tokens_details/cached_tokens");
                state.usage.cache_read_tokens = (cached > 0).then_some(cached);
            }
            state.stop_reason = StopReason::Stop;
        }
        "response.incomplete" => {
            let reason = value
                .pointer("/incomplete_details/reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            state.stop_reason = if reason == "max_output_tokens" {
                StopReason::Length
            } else {
                StopReason::Error
            };
        }
        "response.failed" => {
            state.stop_reason = StopReason::Error;
        }
        "error" => {
            let message = get_str(value, "message")
                .or_else(|| super::pointer_str(value, "/error/message"))
                .unwrap_or_else(|| "provider returned an error event".to_string());
            return Err(ModelError::new(
                agent_core::model::ModelErrorKind::Server,
                message,
            ));
        }
        _ => {
            // Unknown event types are ignored for forward compatibility.
        }
    }

    Ok(())
}
