//! Two-turn tool end-to-end: Prompt → model `tool_use` → kernel executes the
//! tool → second request carries the `tool_result` → final assistant text →
//! `AgentEnd`. Session JSONL entries and snapshot messages are asserted too.

use std::fs;

mod common;

use agent_protocol::AgentEventPayload;
use agent_protocol::LlmContent;
use common::{collect_until_end, setup_with_temp, text_turn, tool_call_turn};

#[tokio::test]
async fn tool_call_then_result_continues_to_final_text() {
    let temp = tempfile::TempDir::new().expect("temp");
    let notes = temp.path().join("notes.txt");
    fs::write(&notes, "hello world\n").expect("notes");

    // Build a runtime whose cwd is the temp dir, wiring the scripted model.
    let env = setup_with_temp(
        &temp,
        vec![
            tool_call_turn(
                "call-1",
                "read",
                &serde_json::json!({ "path": notes }).to_string(),
            ),
            text_turn("读完了，文件里是 hello world。"),
        ],
    )
    .await;

    let reply = env
        .handle
        .send_command(agent_protocol::AgentCommand::Prompt {
            text: "读一下 notes.txt".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "prompt reply: {:?}", reply.error);

    let mut events = env.handle.subscribe_events();
    let events = collect_until_end(&mut events).await;

    // ---- event sequence -------------------------------------------------
    let start_idx = events
        .iter()
        .position(|e| matches!(e.payload, AgentEventPayload::ToolExecutionStart { ref tool_name, .. } if tool_name == "read"));
    let end_idx = events
        .iter()
        .position(|e| matches!(e.payload, AgentEventPayload::ToolExecutionEnd { ref tool_name, .. } if tool_name == "read"));
    assert!(start_idx.is_some(), "missing ToolExecutionStart(read)");
    assert!(end_idx.is_some(), "missing ToolExecutionEnd(read)");
    let start_idx = start_idx.unwrap();
    let end_idx = end_idx.unwrap();
    assert!(start_idx < end_idx, "tool start must precede tool end");
    let agent_end = events
        .iter()
        .position(|e| matches!(e.payload, AgentEventPayload::AgentEnd { .. }))
        .expect("AgentEnd");
    assert!(end_idx < agent_end, "tool end must precede AgentEnd");

    // ---- recorded model requests ---------------------------------------
    let model = env.model.as_ref().expect("model");
    assert_eq!(model.request_count(), 2, "one tool turn + one final turn");
    let has_tool_result = {
        let requests = model.requests.lock().unwrap();
        requests[1].messages.iter().any(|m| {
            m.content
                .iter()
                .any(|c| matches!(c, LlmContent::ToolResult { tool_use_id, .. } if tool_use_id == "call-1"))
        })
    };
    assert!(
        has_tool_result,
        "second request must carry the read tool result"
    );

    // ---- snapshot messages ---------------------------------------------
    let snapshot = env.handle.snapshot().await;
    let kinds: Vec<&str> = snapshot
        .messages
        .iter()
        .map(|m| match m {
            agent_protocol::UiMessage::User { .. } => "user",
            agent_protocol::UiMessage::Assistant { .. } => "assistant",
            agent_protocol::UiMessage::ToolResult { .. } => "toolResult",
            agent_protocol::UiMessage::SystemNotice { .. } => "systemNotice",
            agent_protocol::UiMessage::CompactionDivider { .. } => "compaction",
            agent_protocol::UiMessage::Custom { .. } => "custom",
        })
        .collect();
    assert_eq!(kinds, vec!["user", "assistant", "toolResult", "assistant"]);

    // ---- session JSONL entries ----------------------------------------
    let file = snapshot.session_file_path.expect("session file");
    let text = fs::read_to_string(&file).expect("read session file");
    let roles: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v.get("type").and_then(|t| t.as_str()) == Some("message"))
        .filter_map(|v| v.get("message")?.get("role")?.as_str().map(String::from))
        .collect();
    assert_eq!(roles, vec!["user", "assistant", "toolResult", "assistant"]);

    env.runtime.shutdown().await;
}
