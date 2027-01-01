use agent_protocol::{AgentCommand, AgentEventPayload, ThinkingLevel};

mod common;
use common::{setup, text_turn};

#[tokio::test]
async fn settings_commands_update_snapshot_and_emit_events() {
    let env = setup(vec![text_turn("ok")]).await;
    let mut events = env.handle.subscribe_events();

    let reply = env
        .handle
        .send_command(AgentCommand::SetModel {
            provider: "mock".to_string(),
            model_id: "mock-model".to_string(),
        })
        .await;
    assert!(reply.ok, "set_model: {:?}", reply.error);

    let reply = env
        .handle
        .send_command(AgentCommand::SetThinkingLevel {
            level: ThinkingLevel::High,
        })
        .await;
    assert!(reply.ok, "set_thinking: {:?}", reply.error);

    let reply = env
        .handle
        .send_command(AgentCommand::SetActiveTools {
            names: vec!["bash".to_string()],
        })
        .await;
    assert!(reply.ok, "set_active_tools: {:?}", reply.error);

    let snap = env.handle.snapshot().await;
    assert_eq!(snap.provider, "mock");
    assert_eq!(snap.model_id, "mock-model");
    assert!(snap.active_tool_names.iter().any(|x| x == "bash"));

    let mut saw_model = false;
    let mut saw_thinking = false;
    let mut saw_active = false;
    while let Ok(ev) = events.try_recv() {
        match ev.payload {
            AgentEventPayload::ModelChanged { .. } => saw_model = true,
            AgentEventPayload::ThinkingLevelChanged { .. } => saw_thinking = true,
            AgentEventPayload::ActiveToolsChanged { .. } => saw_active = true,
            _ => {}
        }
    }
    assert!(saw_model && saw_thinking && saw_active, "missing event");

    env.runtime.shutdown().await;
}

#[tokio::test]
async fn list_tools_and_sessions() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::ListRegisteredTools)
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    assert!(reply
        .data
        .get("tools")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false));

    let reply = env
        .handle
        .send_command(AgentCommand::ListSessions {
            limit: None,
            offset: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    assert!(
        reply
            .data
            .get("total")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            >= 1
    );

    env.runtime.shutdown().await;
}

#[tokio::test]
async fn invalid_cwd_returns_error_not_panic() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::SetCwd {
            path: "/nonexistent/termux/super/definitely/missing".to_string(),
        })
        .await;
    assert!(!reply.ok, "expected invalid cwd error");
    assert!(reply.error.is_some());

    env.runtime.shutdown().await;
}
