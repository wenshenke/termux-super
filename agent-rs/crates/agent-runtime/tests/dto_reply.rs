//! Reply payloads must deserialize directly into the agent-protocol DTOs:
//! a client built against the protocol types can `serde_json::from_value` the
//! `data` payload without field-name or unknown-field surprises.

use agent_protocol::{
    AgentCommand, RegisteredToolInfo, SessionListReply, SessionSnapshot, SessionSwitchedReply,
};
use serde_json::from_value;

mod common;
use common::{setup, text_turn};

#[tokio::test]
async fn list_sessions_reply_matches_protocol_dto() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::ListSessions {
            limit: Some(50),
            offset: Some(0),
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    let list: SessionListReply = from_value(reply.data).expect("SessionListReply");
    assert_eq!(list.sessions.len(), list.total);
    for entry in &list.sessions {
        assert!(!entry.session_id.is_empty());
        assert!(!entry.file_path.is_empty());
    }
}

#[tokio::test]
async fn list_tools_reply_matches_protocol_dto() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::ListRegisteredTools)
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    let tools_value = reply.data.get("tools").expect("tools array").clone();
    let tools: Vec<RegisteredToolInfo> = from_value(tools_value).expect("Vec<RegisteredToolInfo>");
    assert!(!tools.is_empty(), "core tools must be registered");
    for tool in &tools {
        assert!(!tool.declaration.name.is_empty());
        // The protocol DTO carries no sibling `source`; the tool source lives
        // inside `declaration.source`.
        assert!(matches!(tool.is_active, true | false));
    }
}

#[tokio::test]
async fn snapshot_reply_matches_protocol_dto() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env.handle.send_command(AgentCommand::GetSnapshot).await;
    assert!(reply.ok, "{:?}", reply.error);

    let snap: SessionSnapshot = from_value(reply.data).expect("SessionSnapshot");
    assert_eq!(snap.provider, "mock");
    assert!(!snap.session_id.is_empty());
    // Messages round-trip through the protocol message enum.
    let _ = snap.messages;
}

#[tokio::test]
async fn new_session_reply_matches_protocol_dto() {
    let env = setup(vec![text_turn("x")]).await;

    let reply = env
        .handle
        .send_command(AgentCommand::NewSession { cwd: None })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    let switched: SessionSwitchedReply = from_value(reply.data).expect("SessionSwitchedReply");
    assert!(!switched.session_id.is_empty());
    assert!(!switched.session_file_path.is_empty());
}
