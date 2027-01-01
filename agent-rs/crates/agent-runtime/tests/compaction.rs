use agent_protocol::{AgentCommand, AgentEventPayload};

mod common;
use common::{collect_until_end, setup, text_turn};

#[tokio::test]
async fn manual_compact_emits_start_end_pair() {
    let mut env = setup(vec![text_turn("你好"), text_turn("摘要：保留近期要点")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::Prompt {
            text: "打个招呼".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    collect_until_end(&mut env.events).await;

    let reply = env
        .handle
        .send_command(AgentCommand::Compact {
            custom_instructions: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    let mut saw_start = false;
    let mut saw_end = false;
    while let Ok(ev) = env.events.try_recv() {
        match ev.payload {
            AgentEventPayload::CompactionStart { .. } => saw_start = true,
            AgentEventPayload::CompactionEnd { .. } => saw_end = true,
            _ => {}
        }
    }
    assert!(saw_start && saw_end, "compaction event pair missing");

    env.runtime.shutdown().await;
}
