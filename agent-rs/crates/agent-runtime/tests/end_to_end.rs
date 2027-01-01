mod common;

use agent_protocol::{AgentCommand, AgentEventPayload};
use common::{collect_until_end, setup, text_turn};

#[tokio::test]
async fn prompt_then_agent_end_streaming() {
    let mut env = setup(vec![text_turn("你好，世界")]).await;
    let reply = env
        .handle
        .send_command(AgentCommand::Prompt {
            text: "打招呼".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "reply should be ok: {:?}", reply.error);

    let events = collect_until_end(&mut env.events).await;
    assert!(!events.is_empty(), "expected at least one event");

    // AgentEnd emitted exactly once.
    let end_count = events
        .iter()
        .filter(|e| matches!(e.payload, AgentEventPayload::AgentEnd { .. }))
        .count();
    assert_eq!(end_count, 1, "AgentEnd must be emitted exactly once");

    // Seq strictly increasing and starting at 1.
    assert_eq!(events.first().unwrap().seq, 1);
    for pair in events.windows(2) {
        assert!(pair[1].seq > pair[0].seq, "seq must be strictly increasing");
    }

    let snapshot = env.handle.snapshot().await;
    assert_eq!(snapshot.provider, "mock");
    assert_eq!(snapshot.model_id, "mock-model");
    assert!(matches!(snapshot.run_state, agent_protocol::RunState::Idle));

    env.runtime.shutdown().await;
}

#[tokio::test]
async fn snapshot_returns_consistent_model() {
    let env = setup(vec![text_turn("x")]).await;
    let snap = env.handle.snapshot().await;
    assert!(!snap.session_id.is_empty());
    assert!(snap.session_file_path.is_some());
    env.runtime.shutdown().await;
}
