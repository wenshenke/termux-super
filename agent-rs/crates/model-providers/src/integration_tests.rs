//! U16-style offline tests: constructed SSE byte streams fed through the real
//! parser + adapter pipeline, with assertions on the final unified message.

use agent_core::model::{ModelResolver, ProviderApi};
use agent_protocol::{
    AssistantContent, LlmContent, LlmMessage, LlmRole, LlmTool, LlmToolResultContent, StopReason,
    ThinkingLevel,
};
use serde_json::json;

use crate::testutil::{
    body_for, collect_deltas, parse_sse, test_model, test_registry, test_request,
};

fn content_text(content: &[AssistantContent], index: usize) -> Option<&str> {
    match content.get(index) {
        Some(AssistantContent::Text { text }) => Some(text),
        _ => None,
    }
}

#[tokio::test]
async fn u16_openai_chat_interleaved_tool_calls_and_chinese() {
    let body = [
        r#"data: {"choices":[{"delta":{"reasoning_content":"正在思考：先规划步骤。"}}]}"#,
        r#"data: {"choices":[{"delta":{"content":"你好，世界，这是一条中文回复。"}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","type":"function","function":{"name":"bash","arguments":"{\"command\": \"l"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","type":"function","function":{"name":"read","arguments":"{\"path\": \""}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"s -la\"}"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"function":{"arguments":"/b.txt\"}"}}]}}]}"#,
        r#"data: {"choices":[{"finish_reason":"tool_calls"}]}"#,
        r#"data: {"usage":{"prompt_tokens":12,"completion_tokens":8,"prompt_tokens_details":{"cached_tokens":5}}}"#,
    ]
    .join("\n\n");

    let events = parse_sse(&body, 20270101);
    let (state, deltas) = collect_deltas(ProviderApi::OpenAiChat, events)
        .await
        .expect("no adapter error");

    let usage = state.usage;
    let stop_reason = state.stop_reason;
    let content = state.finalize_blocks();

    // Deltas: thinking + text + two tool calls were emitted in order.
    assert!(deltas
        .iter()
        .any(|d| matches!(d, agent_protocol::AssistantDelta::ThinkingStart)));
    assert!(deltas
        .iter()
        .any(|d| matches!(d, agent_protocol::AssistantDelta::TextStart)));
    assert!(deltas
        .iter()
        .any(|d| matches!(d, agent_protocol::AssistantDelta::ToolCallStart { .. })));

    let thinking = match &content[0] {
        AssistantContent::Thinking {
            thinking,
            signature,
            ..
        } => {
            assert!(signature.is_none());
            thinking
        }
        other => panic!("expected thinking block, got {other:?}"),
    };
    assert_eq!(thinking, "正在思考：先规划步骤。");

    assert_eq!(
        content_text(&content, 1),
        Some("你好，世界，这是一条中文回复。")
    );

    let tool0 = match &content[2] {
        AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            ..
        } => (id, name, arguments_json),
        other => panic!("expected tool call, got {other:?}"),
    };
    assert_eq!(tool0.0, "call_a");
    assert_eq!(tool0.1, "bash");
    assert_eq!(tool0.2, "{\"command\":\"ls -la\"}");

    let tool1 = match &content[3] {
        AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            ..
        } => (id, name, arguments_json),
        other => panic!("expected tool call, got {other:?}"),
    };
    assert_eq!(tool1.0, "call_b");
    assert_eq!(tool1.1, "read");
    assert_eq!(tool1.2, "{\"path\":\"/b.txt\"}");

    assert_eq!(usage.input_tokens, 12);
    assert_eq!(usage.output_tokens, 8);
    assert_eq!(usage.cache_read_tokens, Some(5));
    assert_eq!(stop_reason, StopReason::ToolUse);
}

#[tokio::test]
async fn u16_openai_responses_flow() {
    let body = [
        r#"data: {"type":"response.reasoning_summary_text.delta","delta":"推理摘要"}"#,
        r#"data: {"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_x","name":"bash","arguments":""}}"#,
        r#"data: {"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"command\": \""}"#,
        r#"data: {"type":"response.function_call_arguments.delta","output_index":0,"delta":"pwd\"}"}"#,
        r#"data: {"type":"response.function_call_arguments.done","output_index":0,"arguments":"{\"command\": \"pwd\"}"}"#,
        r#"data: {"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","call_id":"call_x","name":"bash","arguments":"{\"command\": \"pwd\"}"}}"#,
        r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":20,"output_tokens":10,"input_tokens_details":{"cached_tokens":3}}}}"#,
    ]
    .join("\n\n");

    let events = parse_sse(&body, 777);
    let (state, _deltas) = collect_deltas(ProviderApi::OpenAiResponses, events)
        .await
        .expect("no adapter error");
    let usage = state.usage;
    let stop_reason = state.stop_reason;
    let content = state.finalize_blocks();

    let thinking = match &content[0] {
        AssistantContent::Thinking { thinking, .. } => thinking,
        other => panic!("expected thinking, got {other:?}"),
    };
    assert_eq!(thinking, "推理摘要");

    let tool = match &content[1] {
        AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            ..
        } => (id, name, arguments_json),
        other => panic!("expected tool call, got {other:?}"),
    };
    assert_eq!(tool.0, "call_x");
    assert_eq!(tool.1, "bash");
    assert_eq!(tool.2, "{\"command\":\"pwd\"}");

    assert_eq!(usage.input_tokens, 20);
    assert_eq!(usage.output_tokens, 10);
    assert_eq!(usage.cache_read_tokens, Some(3));
    assert_eq!(stop_reason, StopReason::Stop);
}

#[tokio::test]
async fn u16_openai_responses_incomplete_maps_to_length() {
    let body = r#"data: {"type":"response.incomplete","incomplete_details":{"reason":"max_output_tokens"}}"#;
    let events = parse_sse(body, 1);
    let (state, _) = collect_deltas(ProviderApi::OpenAiResponses, events)
        .await
        .expect("no adapter error");
    assert_eq!(state.stop_reason, StopReason::Length);
}

#[tokio::test]
async fn u16_anthropic_thinking_redacted_tool_use_and_usage() {
    let body = [
        r#"data: {"type":"message_start","message":{"usage":{"input_tokens":30,"output_tokens":2,"cache_creation_input_tokens":4,"cache_read_input_tokens":6}}}"#,
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"开始思考","signature":""}}"#,
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"中，规划步骤。"}}"#,
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig-123"}}"#,
        r#"data: {"type":"content_block_stop","index":0}"#,
        r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque-redacted"}}"#,
        r#"data: {"type":"content_block_stop","index":1}"#,
        r#"data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"read"}}"#,
        r#"data: {"type":"content_block_delta","index":2,"delta":{"type":"partial_json_delta","partial_json":"{\"path\": \"/f"}}"#,
        r#"data: {"type":"content_block_delta","index":2,"delta":{"type":"partial_json_delta","partial_json":"/b.txt\"}"}}"#,
        r#"data: {"type":"content_block_stop","index":2}"#,
        r#"data: {"type":"message_delta","stop_reason":"tool_use","usage":{"output_tokens":14}}"#,
        r#"data: {"type":"message_stop"}"#,
    ]
    .join("\n\n");

    let events = parse_sse(&body, 4242);
    let (state, _deltas) = collect_deltas(ProviderApi::Anthropic, events)
        .await
        .expect("no adapter error");
    let usage = state.usage;
    let stop_reason = state.stop_reason;
    let content = state.finalize_blocks();

    let thinking = match &content[0] {
        AssistantContent::Thinking {
            thinking,
            signature,
            redacted_data,
        } => {
            assert_eq!(signature.as_deref(), Some("sig-123"));
            assert!(redacted_data.is_none());
            thinking
        }
        other => panic!("expected thinking block, got {other:?}"),
    };
    assert_eq!(thinking, "开始思考中，规划步骤。");

    let redacted = match &content[1] {
        AssistantContent::Thinking { redacted_data, .. } => redacted_data,
        other => panic!("expected redacted thinking, got {other:?}"),
    };
    assert_eq!(redacted.as_deref(), Some("opaque-redacted"));

    let tool = match &content[2] {
        AssistantContent::ToolCall {
            id,
            name,
            arguments_json,
            ..
        } => (id, name, arguments_json),
        other => panic!("expected tool call, got {other:?}"),
    };
    assert_eq!(tool.0, "toolu_1");
    assert_eq!(tool.1, "read");
    assert_eq!(tool.2, "{\"path\":\"/f/b.txt\"}");

    assert_eq!(usage.input_tokens, 30);
    assert_eq!(usage.output_tokens, 14);
    assert_eq!(usage.cache_write_tokens, Some(4));
    assert_eq!(usage.cache_read_tokens, Some(6));
    assert_eq!(stop_reason, StopReason::ToolUse);
}

// ---- request body construction ---------------------------------------------

fn sample_messages() -> Vec<LlmMessage> {
    vec![
        LlmMessage::user_text("你好"),
        LlmMessage {
            role: LlmRole::User,
            content: vec![LlmContent::Image {
                data_base64: "aaaa".to_string(),
                mime_type: "image/png".to_string(),
            }],
        },
        LlmMessage {
            role: LlmRole::Assistant,
            content: vec![LlmContent::ToolUse {
                id: "c1".to_string(),
                name: "bash".to_string(),
                input: json!({"command": "ls"}),
            }],
        },
        LlmMessage {
            role: LlmRole::Tool,
            content: vec![LlmContent::ToolResult {
                tool_use_id: "c1".to_string(),
                content: vec![LlmToolResultContent::Text {
                    text: "ok".to_string(),
                }],
                is_error: false,
            }],
        },
    ]
}

fn sample_tools() -> Vec<LlmTool> {
    vec![LlmTool {
        name: "bash".to_string(),
        description: "run shell".to_string(),
        parameters: json!({"type": "object", "properties": {"command": {"type": "string"}}}),
    }]
}

#[tokio::test]
async fn chat_request_body_shape() {
    let model = test_model(ProviderApi::OpenAiChat);
    let request = test_request(
        &model,
        sample_messages(),
        sample_tools(),
        ThinkingLevel::Medium,
    );
    let (url, body) = body_for(&model, &request).expect("build");

    assert!(url.ends_with("/chat/completions"), "url: {url}");
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["stream"], json!(true));
    assert_eq!(body["stream_options"]["include_usage"], json!(true));
    assert_eq!(body["reasoning_effort"], "medium");

    // System prompt becomes a system message.
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][0]["content"], "system instructions");

    // Tools are nested under `function`.
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "bash");
    assert!(body["tools"][0].get("function").is_some());

    // Image uses image_url data URL.
    let image_user = &body["messages"][2];
    assert_eq!(image_user["content"][0]["type"], "image_url");
    assert!(image_user["content"][0]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));

    // Assistant tool use maps to tool_calls.
    let assistant = &body["messages"][3];
    assert_eq!(assistant["tool_calls"][0]["id"], "c1");
    assert_eq!(assistant["tool_calls"][0]["function"]["name"], "bash");

    // Tool result maps to role tool.
    let tool = &body["messages"][4];
    assert_eq!(tool["role"], "tool");
    assert_eq!(tool["tool_call_id"], "c1");
}

#[tokio::test]
async fn chat_thinking_off_omits_effort() {
    let model = test_model(ProviderApi::OpenAiChat);
    let request = test_request(&model, vec![], sample_tools(), ThinkingLevel::Off);
    let (_, body) = body_for(&model, &request).expect("build");
    assert!(body.get("reasoning_effort").is_none());
}

#[tokio::test]
async fn responses_request_body_shape() {
    let model = test_model(ProviderApi::OpenAiResponses);
    let request = test_request(
        &model,
        sample_messages(),
        sample_tools(),
        ThinkingLevel::High,
    );
    let (url, body) = body_for(&model, &request).expect("build");

    assert!(url.ends_with("/responses"), "url: {url}");
    assert_eq!(body["instructions"], "system instructions");
    assert_eq!(body["stream"], json!(true));

    // Flat tools, no nested `function`.
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["name"], "bash");
    assert!(body["tools"][0].get("function").is_none());

    // reasoning carries effort + summary.
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(body["reasoning"]["summary"], "auto");

    // Assistant tool use becomes a function_call input item.
    let assistant = body["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call")
        .unwrap();
    assert_eq!(assistant["call_id"], "c1");
    assert_eq!(assistant["name"], "bash");

    // Tool result becomes function_call_output.
    let output = body["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .unwrap();
    assert_eq!(output["call_id"], "c1");
}

#[tokio::test]
async fn anthropic_request_body_shape_and_url_dedup() {
    let model = test_model(ProviderApi::Anthropic);
    let messages = vec![
        LlmMessage::user_text("你好"),
        LlmMessage {
            role: LlmRole::Tool,
            content: vec![LlmContent::ToolResult {
                tool_use_id: "c1".to_string(),
                content: vec![LlmToolResultContent::Text {
                    text: "result one".to_string(),
                }],
                is_error: false,
            }],
        },
        LlmMessage {
            role: LlmRole::Tool,
            content: vec![LlmContent::ToolResult {
                tool_use_id: "c2".to_string(),
                content: vec![LlmToolResultContent::Text {
                    text: "result two".to_string(),
                }],
                is_error: true,
            }],
        },
    ];
    let request = test_request(&model, messages, sample_tools(), ThinkingLevel::Medium);
    let (url, body) = body_for(&model, &request).expect("build");

    assert!(url.ends_with("/v1/messages"), "url: {url}");
    assert_eq!(body["system"], "system instructions");
    // max_tokens is required.
    assert!(body.get("max_tokens").is_some());

    // Two tool results merged into one user message content array.
    let tool_user = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["content"][0]["type"] == "tool_result")
        .unwrap();
    let content = tool_user["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[0]["tool_use_id"], "c1");
    assert_eq!(content[0]["is_error"], json!(false));
    assert_eq!(content[1]["tool_use_id"], "c2");
    assert_eq!(content[1]["is_error"], json!(true));

    // Tools use input_schema.
    assert_eq!(body["tools"][0]["name"], "bash");
    assert!(body["tools"][0].get("input_schema").is_some());

    // Thinking enabled: budget >= 1024 and below max_tokens.
    let budget = body["thinking"]["budget_tokens"].as_u64().unwrap();
    assert!(budget >= 1024);
    assert!(budget < body["max_tokens"].as_u64().unwrap());

    // Image uses base64 source.
    let with_image = vec![LlmMessage {
        role: LlmRole::User,
        content: vec![LlmContent::Image {
            data_base64: "bbbb".to_string(),
            mime_type: "image/jpeg".to_string(),
        }],
    }];
    let req2 = test_request(&model, with_image, vec![], ThinkingLevel::Off);
    let (_, body2) = body_for(&model, &req2).expect("build");
    assert!(body2.get("thinking").is_none());
    let image = &body2["messages"][0]["content"][0];
    assert_eq!(image["type"], "image");
    assert_eq!(image["source"]["media_type"], "image/jpeg");
    assert_eq!(image["source"]["data"], "bbbb");
}

#[tokio::test]
async fn anthropic_base_url_without_v1_and_with_v1() {
    let mut model = test_model(ProviderApi::Anthropic);
    model.base_url = "https://api.anthropic.com".to_string();
    let request = test_request(&model, vec![], vec![], ThinkingLevel::Off);
    let (url, _) = body_for(&model, &request).expect("build");
    assert_eq!(url, "https://api.anthropic.com/v1/messages");

    model.base_url = "https://api.anthropic.com/v1".to_string();
    let (url, _) = body_for(&model, &request).expect("build");
    assert_eq!(url, "https://api.anthropic.com/v1/messages");
    assert!(!url.contains("/v1/v1"));
}

#[tokio::test]
async fn resolver_uses_default_base_url_and_resolves_credentials() {
    let registry = test_registry(ProviderApi::OpenAiChat);
    let resolved = registry
        .resolve("test-provider", "test-model")
        .await
        .expect("resolved");
    assert_eq!(resolved.base_url, "https://api.openai.com/v1");
    assert_eq!(resolved.api_key, "test-secret");
    assert_eq!(resolved.context_window, 32000);

    let models = registry.list_models();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].model_id, "test-model");

    assert!(registry.resolve("missing", "test-model").await.is_err());
    assert!(registry
        .resolve("test-provider", "missing-model")
        .await
        .is_err());
}

#[tokio::test]
async fn resolver_default_base_url_per_protocol() {
    let registry = test_registry(ProviderApi::Anthropic);
    let resolved = registry
        .resolve("test-provider", "test-model")
        .await
        .expect("resolved");
    assert_eq!(resolved.base_url, "https://api.anthropic.com");
}
