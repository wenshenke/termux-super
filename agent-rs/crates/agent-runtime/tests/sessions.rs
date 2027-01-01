use agent_protocol::AgentCommand;

mod common;
use common::{setup, text_turn};

#[tokio::test]
async fn new_list_resume_and_rename_session() {
    let env = setup(vec![text_turn("x")]).await;
    let original = env.handle.snapshot().await;
    let original_path = original.session_file_path.expect("original path");

    let reply = env
        .handle
        .send_command(AgentCommand::NewSession { cwd: None })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let new_path = reply
        .data
        .get("sessionFilePath")
        .and_then(|v| v.as_str())
        .expect("new session path")
        .to_string();
    assert_ne!(new_path, original_path);

    let reply = env
        .handle
        .send_command(AgentCommand::SetSessionName {
            name: "第二会话".to_string(),
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let snap = env.handle.snapshot().await;
    assert_eq!(snap.session_name.as_deref(), Some("第二会话"));

    let reply = env
        .handle
        .send_command(AgentCommand::ListSessions {
            limit: None,
            offset: None,
        })
        .await;
    assert_eq!(reply.data.get("total").and_then(|v| v.as_u64()), Some(2));

    let reply = env
        .handle
        .send_command(AgentCommand::ResumeSession {
            session_file_path: original_path.clone(),
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let snap = env.handle.snapshot().await;
    assert_eq!(
        snap.session_file_path.as_deref(),
        Some(original_path.as_str())
    );

    let reply = env
        .handle
        .send_command(AgentCommand::SetSessionLabel {
            id: snap.leaf_id.clone(),
            label: "书签".to_string(),
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    env.runtime.shutdown().await;
}
