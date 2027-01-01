//! Conversion layer tests: U17 cross-provider cleaning and the §4.7.3 invariants.

mod common;

use agent_core::convert_to_llm;
use agent_core::model::ProviderApi;
use agent_protocol::{
    AgentMessage, AssistantContent, LlmContent, LlmRole, ToolDeclaration, ToolResultContent,
    UserContent,
};
use serde_json::json;

fn assistant(messages: Vec<AssistantContent>) -> AgentMessage {
    AgentMessage::Assistant {
        content: messages,
        api: None,
        provider: None,
        model: None,
        usage: None,
        stop_reason: Some(agent_protocol::StopReason::Stop),
        error_message: None,
        timestamp: agent_protocol::now_ms(),
    }
}

fn user(text: &str) -> AgentMessage {
    AgentMessage::User {
        content: vec![UserContent::Text { text: text.into() }],
        timestamp: agent_protocol::now_ms(),
    }
}

fn tool_result(id: &str, text: &str) -> AgentMessage {
    AgentMessage::ToolResult {
        tool_call_id: id.to_string(),
        tool_name: "bash".into(),
        content: vec![ToolResultContent::Text { text: text.into() }],
        is_error: false,
        details: None,
        timestamp: agent_protocol::now_ms(),
    }
}

#[test]
fn orphan_tool_results_are_dropped() {
    let messages = vec![user("hi"), tool_result("missing-id", "stale")];
    let out = convert_to_llm(&messages, ProviderApi::Anthropic, true);
    assert!(out.iter().all(|m| m.role != LlmRole::Tool));
}

#[test]
fn dangling_tool_calls_get_synthetic_error_result() {
    let messages = vec![assistant(vec![AssistantContent::ToolCall {
        id: "call-1".into(),
        name: "bash".into(),
        arguments_json: r#"{"command":"ls"}"#.into(),
        raw_arguments: None,
    }])];
    let out = convert_to_llm(&messages, ProviderApi::OpenAiChat, true);
    let last = out.last().expect("synthetic result appended");
    match last.content.first() {
        Some(LlmContent::ToolResult { is_error, .. }) => assert!(is_error),
        other => panic!("expected tool result, got {other:?}"),
    }
}

#[test]
fn thinking_is_retained_only_for_anthropic() {
    let messages = vec![assistant(vec![
        AssistantContent::Thinking {
            thinking: "reasoning".into(),
            signature: Some("sig-abc".into()),
            redacted_data: None,
        },
        AssistantContent::Text {
            text: "done".into(),
        },
    ])];

    let anthropic = convert_to_llm(&messages, ProviderApi::Anthropic, true);
    let has_thinking = anthropic
        .iter()
        .flat_map(|m| m.content.iter())
        .any(|c| match c {
            LlmContent::Thinking {
                signature: Some(s), ..
            } => s == "sig-abc",
            _ => false,
        });
    assert!(has_thinking, "anthropic keeps the thinking signature");

    let openai = convert_to_llm(&messages, ProviderApi::OpenAiChat, true);
    let has_thinking = openai
        .iter()
        .flat_map(|m| m.content.iter())
        .any(|c| matches!(c, LlmContent::Thinking { .. }));
    assert!(!has_thinking, "openai strips history thinking blocks");
}

#[test]
fn tool_call_id_is_normalized_and_pairs_with_result() {
    // Non-ASCII / punctuation in the id must be sanitized deterministically.
    let messy = "tool-u 0?段";
    let messages = vec![
        assistant(vec![AssistantContent::ToolCall {
            id: messy.into(),
            name: "bash".into(),
            arguments_json: "{}".into(),
            raw_arguments: None,
        }]),
        tool_result(messy, "ok"),
    ];

    let out = convert_to_llm(&messages, ProviderApi::OpenAiChat, true);
    let tool_use = out
        .iter()
        .flat_map(|m| m.content.iter())
        .find_map(|c| match c {
            LlmContent::ToolUse { id, .. } => Some(id.clone()),
            _ => None,
        })
        .expect("tool use block");
    assert!(tool_use
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));

    let tool_result = out
        .iter()
        .flat_map(|m| m.content.iter())
        .find_map(|c| match c {
            LlmContent::ToolResult { tool_use_id, .. } => Some(tool_use_id.clone()),
            _ => None,
        })
        .expect("tool result block");
    assert_eq!(tool_use, tool_result, "call and result ids stay paired");
}

#[test]
fn images_are_stripped_when_unsupported_with_placeholder() {
    let messages = vec![AgentMessage::User {
        content: vec![UserContent::Image {
            data_base64: None,
            path: Some("/nonexistent.png".into()),
            mime_type: "image/png".into(),
        }],
        timestamp: agent_protocol::now_ms(),
    }];
    let out = convert_to_llm(&messages, ProviderApi::OpenAiChat, false);
    let text = out
        .iter()
        .flat_map(|m| m.content.iter())
        .find_map(|c| match c {
            LlmContent::Text { text } => Some(text.clone()),
            _ => None,
        })
        .expect("placeholder text");
    assert!(text.contains("[image omitted]"));
}

#[test]
fn custom_messages_without_display_are_excluded() {
    let messages = vec![
        AgentMessage::Custom {
            custom_type: "note".into(),
            content: Some("hidden note".into()),
            display: false,
            details: None,
            timestamp: agent_protocol::now_ms(),
        },
        AgentMessage::Custom {
            custom_type: "note".into(),
            content: Some("visible".into()),
            display: true,
            details: None,
            timestamp: agent_protocol::now_ms(),
        },
    ];
    let out = convert_to_llm(&messages, ProviderApi::OpenAiChat, true);
    let texts: Vec<String> = out
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|c| match c {
            LlmContent::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t == "visible"));
    assert!(!texts.iter().any(|t| t == "hidden note"));
}

#[test]
fn system_declaration_messages_become_system_text() {
    let decl = ToolDeclaration {
        name: "browser".into(),
        label: "Browser".into(),
        description: "x".into(),
        prompt_snippet: None,
        prompt_guidelines: vec![],
        parameters: json!({}),
        exposure: agent_protocol::ToolExposure::Deferred,
        default_active: false,
        execution_mode: agent_protocol::ExecutionMode::Parallel,
        source: None,
    };
    let messages = vec![
        AgentMessage::System {
            content: "Active tool set changed".into(),
            tools_added: vec![decl],
            tools_removed: vec![],
            timestamp: agent_protocol::now_ms(),
        },
        user("hi"),
    ];
    let out = convert_to_llm(&messages, ProviderApi::Anthropic, true);
    let system = out.first().expect("system message present");
    assert_eq!(system.role, LlmRole::System);
    let text = match system.content.first() {
        Some(LlmContent::Text { text }) => text,
        other => panic!("expected system text, got {other:?}"),
    };
    assert!(text.contains("browser"));
    assert!(out.iter().skip(1).all(|m| m.role != LlmRole::System));
}

#[test]
fn consecutive_tool_results_remain_separate_messages() {
    let messages = vec![
        assistant(vec![
            AssistantContent::ToolCall {
                id: "a".into(),
                name: "x".into(),
                arguments_json: "{}".into(),
                raw_arguments: None,
            },
            AssistantContent::ToolCall {
                id: "b".into(),
                name: "y".into(),
                arguments_json: "{}".into(),
                raw_arguments: None,
            },
        ]),
        tool_result("a", "one"),
        tool_result("b", "two"),
    ];
    let out = convert_to_llm(&messages, ProviderApi::Anthropic, true);
    let tool_msgs: Vec<_> = out.iter().filter(|m| m.role == LlmRole::Tool).collect();
    assert_eq!(tool_msgs.len(), 2, "two independent tool result messages");
}
