//! Conversation conversion: `AgentMessage` history → provider-neutral
//! [`LlmMessage`] list (design 4.7.3 / 5.4 / U17).
//!
//! Hard invariants enforced here:
//! - every tool result refers to a preceding, unpaired tool call; orphan
//!   results are dropped; dangling tool calls get an in-memory synthetic
//!   error result (the JSONL history is never mutated);
//! - thinking blocks keep their `signature` only for the Anthropic target,
//!   otherwise history thinking is stripped;
//! - tool call ids are normalized to `[A-Za-z0-9_-]+` with a stable mapping
//!   so call and result references stay aligned;
//! - images are dropped when the model does not support vision, with a text
//!   placeholder; path-only images are read and base64-encoded here.

use std::collections::{HashMap, HashSet};

use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::Engine;
use serde_json::{json, Value};

use agent_protocol::{
    AgentMessage, AssistantContent, LlmContent, LlmMessage, LlmRole, LlmTool, LlmToolResultContent,
    ToolDeclaration, ToolResultContent, UserContent,
};

use crate::model::ProviderApi;

/// Convert the internal history into provider-neutral LLM messages.
pub fn convert_to_llm(
    messages: &[AgentMessage],
    target_api: ProviderApi,
    supports_images: bool,
) -> Vec<LlmMessage> {
    let anthropic = target_api == ProviderApi::Anthropic;

    // open tool call ids: original -> sanitized id, still awaiting a result.
    let mut open: HashMap<String, String> = HashMap::new();
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut out: Vec<LlmMessage> = Vec::new();
    let mut system_lines: Vec<String> = Vec::new();

    for msg in messages {
        match msg {
            AgentMessage::System {
                content,
                tools_added,
                tools_removed,
                ..
            } => {
                let mut line = content.clone();
                if !tools_added.is_empty() {
                    let names: Vec<&str> = tools_added.iter().map(|t| t.name.as_str()).collect();
                    line.push_str(&format!(" [toolsAdded: {}]", names.join(", ")));
                }
                if !tools_removed.is_empty() {
                    line.push_str(&format!(" [toolsRemoved: {}]", tools_removed.join(", ")));
                }
                if !line.trim().is_empty() {
                    system_lines.push(line);
                }
            }
            AgentMessage::Custom {
                display, content, ..
            } => {
                // Unmapped custom messages never reach the model (design 4.7.5).
                if !display {
                    continue;
                }
                if let Some(text) = content {
                    out.push(LlmMessage::user_text(text));
                }
            }
            AgentMessage::User { content, .. } => {
                let blocks: Vec<LlmContent> = content
                    .iter()
                    .flat_map(|c| map_user_content(c, supports_images))
                    .collect();
                if !blocks.is_empty() {
                    out.push(LlmMessage {
                        role: LlmRole::User,
                        content: blocks,
                    });
                }
            }
            AgentMessage::Assistant {
                content,
                api,
                provider,
                model,
                ..
            } => {
                let mut blocks: Vec<LlmContent> = Vec::new();
                for block in content {
                    match block {
                        AssistantContent::Text { text } => {
                            if !text.is_empty() {
                                blocks.push(LlmContent::Text { text: text.clone() });
                            }
                        }
                        AssistantContent::Thinking {
                            thinking,
                            signature,
                            ..
                        } => {
                            if anthropic {
                                blocks.push(LlmContent::Thinking {
                                    thinking: thinking.clone(),
                                    signature: signature.clone(),
                                });
                            }
                            // Non-Anthropic: history thinking is omitted.
                        }
                        AssistantContent::ToolCall {
                            id,
                            name,
                            arguments_json,
                            ..
                        } => {
                            let sanitized = sanitize_id(id, &mut id_map);
                            open.insert(id.clone(), sanitized.clone());
                            let input = serde_json::from_str::<Value>(arguments_json)
                                .unwrap_or(Value::Object(Default::default()));
                            blocks.push(LlmContent::ToolUse {
                                id: sanitized,
                                name: name.clone(),
                                input,
                            });
                        }
                    }
                }
                if blocks.is_empty() {
                    continue;
                }
                let msg = LlmMessage {
                    role: LlmRole::Assistant,
                    content: blocks,
                };
                // Provider/model markers are not part of the neutral message;
                // keep them in the internal history only.
                let _ = (api, provider, model);
                out.push(msg);
            }
            AgentMessage::ToolResult {
                tool_call_id,
                content,
                is_error,
                ..
            } => {
                let Some(sanitized) = open.remove(tool_call_id) else {
                    // Orphan result: no preceding unpaired tool call. Drop it.
                    continue;
                };
                let blocks: Vec<LlmToolResultContent> = content
                    .iter()
                    .flat_map(|c| map_tool_result_content(c, supports_images))
                    .collect();
                out.push(LlmMessage {
                    role: LlmRole::Tool,
                    content: vec![LlmContent::ToolResult {
                        tool_use_id: sanitized,
                        content: blocks,
                        is_error: *is_error,
                    }],
                });
            }
        }
    }

    // Dangling tool calls: synthesize an in-memory interrupted result.
    if !open.is_empty() {
        for (original, sanitized) in open {
            let _ = original;
            out.push(LlmMessage {
                role: LlmRole::Tool,
                content: vec![LlmContent::ToolResult {
                    tool_use_id: sanitized,
                    content: vec![LlmToolResultContent::Text {
                        text: "工具执行被中断，未返回结果。".to_string(),
                    }],
                    is_error: true,
                }],
            });
        }
    }

    if !system_lines.is_empty() {
        let mut messages = Vec::with_capacity(system_lines.len() + out.len());
        messages.push(LlmMessage::system(system_lines.join("\n")));
        messages.extend(out);
        messages
    } else {
        out
    }
}

/// Build the provider-neutral tool schema list from active declarations.
pub fn build_tools(decls: &[ToolDeclaration]) -> Vec<LlmTool> {
    decls
        .iter()
        .map(|d| LlmTool {
            name: d.name.clone(),
            description: d.description.clone(),
            parameters: d.parameters.clone(),
        })
        .collect()
}

fn map_user_content(content: &UserContent, supports_images: bool) -> Vec<LlmContent> {
    match content {
        UserContent::Text { text } => vec![LlmContent::Text { text: text.clone() }],
        UserContent::Image {
            data_base64,
            path,
            mime_type,
        } => {
            if !supports_images {
                return vec![LlmContent::Text {
                    text: "[image omitted]".to_string(),
                }];
            }
            if let Some(b64) = data_base64 {
                return vec![LlmContent::Image {
                    data_base64: b64.clone(),
                    mime_type: mime_type.clone(),
                }];
            }
            match path {
                Some(p) => match read_image_file(p) {
                    Some((b64, mime)) => vec![LlmContent::Image {
                        data_base64: b64,
                        mime_type: mime,
                    }],
                    None => vec![LlmContent::Text {
                        text: format!("[image unreadable: {p}]"),
                    }],
                },
                None => vec![LlmContent::Text {
                    text: "[image omitted]".to_string(),
                }],
            }
        }
    }
}

fn map_tool_result_content(
    content: &ToolResultContent,
    supports_images: bool,
) -> Vec<LlmToolResultContent> {
    match content {
        ToolResultContent::Text { text } => vec![LlmToolResultContent::Text { text: text.clone() }],
        ToolResultContent::Image {
            data_base64,
            path,
            mime_type,
        } => {
            if !supports_images {
                return vec![LlmToolResultContent::Text {
                    text: "[image omitted]".to_string(),
                }];
            }
            if let Some(b64) = data_base64 {
                return vec![LlmToolResultContent::Image {
                    data_base64: b64.clone(),
                    mime_type: mime_type.clone(),
                }];
            }
            match path {
                Some(p) => match read_image_file(p) {
                    Some((b64, mime)) => vec![LlmToolResultContent::Image {
                        data_base64: b64,
                        mime_type: mime,
                    }],
                    None => vec![LlmToolResultContent::Text {
                        text: format!("[image unreadable: {p}]"),
                    }],
                },
                None => vec![LlmToolResultContent::Text {
                    text: "[image omitted]".to_string(),
                }],
            }
        }
    }
}

/// Normalize a tool call id to `[A-Za-z0-9_-]+`, keeping a stable mapping.
fn sanitize_id(original: &str, map: &mut HashMap<String, String>) -> String {
    if let Some(existing) = map.get(original) {
        return existing.clone();
    }
    let mut base: String = original
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if base.is_empty() {
        base = "call".to_string();
    }
    // Avoid collisions between two originals that normalize to the same base.
    let used: HashSet<&String> = map.values().collect();
    let mut candidate = base.clone();
    let mut n = 1;
    while used.contains(&candidate) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    map.insert(original.to_string(), candidate.clone());
    candidate
}

fn read_image_file(path: &str) -> Option<(String, String)> {
    let bytes = std::fs::read(path).ok()?;
    let mime = mime_from_path(path, &bytes);
    Some((B64.encode(&bytes), mime))
}

fn mime_from_path(path: &str, bytes: &[u8]) -> String {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png".to_string()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg".to_string()
    } else if bytes.starts_with(b"GIF8") {
        "image/gif".to_string()
    } else if bytes.len() >= 12 && &bytes[8..12] == b"WEBP" {
        "image/webp".to_string()
    } else {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            "image/jpeg".to_string()
        } else if lower.ends_with(".gif") {
            "image/gif".to_string()
        } else if lower.ends_with(".webp") {
            "image/webp".to_string()
        } else {
            "image/png".to_string()
        }
    }
}

/// Helper exposed for tests / adapters: empty JSON object literal.
pub fn empty_input() -> Value {
    json!({})
}
