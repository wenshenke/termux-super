//! Mid-run steering / follow-up / queue removal: commands sent while a run
//! is streaming are accepted immediately, land in the next request, and a
//! removed queued message is never sent.

use std::sync::Arc;

use agent_core::model::{ModelClient, ModelResolver};
use agent_core::LocalShellRunner;
use agent_protocol::{AgentCommand, QueueKind};
use agent_runtime::{
    AgentRuntime, AgentSessionHandle, ModelsBackend, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;
use tempfile::TempDir;
use tokio::sync::Notify;

mod common;

use common::{collect_until_end, text_turn, MockResolver, ScriptedModel};

fn assemble(temp: &TempDir, model: Arc<ScriptedModel>) -> (Arc<AgentRuntime>, AgentSessionHandle) {
    let paths = AgentPaths::new(temp.path().to_path_buf());
    let resolver = Arc::new(MockResolver::new("mock", "mock-model", 32_768, 4_096));
    let models = ModelsBackend {
        client: model.clone() as Arc<dyn ModelClient>,
        resolver: resolver as Arc<dyn ModelResolver>,
        registry: None,
    };
    let bridges = HostBridges {
        shell: Arc::new(LocalShellRunner),
        terminal: Arc::new(UnsupportedTerminalBridge),
        browser: Arc::new(UnsupportedBrowserBridge),
        files_ui: Arc::new(UnsupportedFilesUiBridge),
    };
    let options = RuntimeOptions {
        paths,
        bridges,
        models,
        bundled_skills_dir: None,
        external_extensions_dir: None,
        default_cwd: temp.path().to_path_buf(),
        initial_session_file: None,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    };
    let runtime = AgentRuntime::new(options).expect("runtime");
    let handle = runtime.handle();
    (runtime, handle)
}

fn gated_model(
    turns: Vec<Vec<agent_protocol::AssistantDelta>>,
) -> (Arc<ScriptedModel>, Arc<Notify>, Arc<Notify>) {
    let gate = Arc::new(Notify::new());
    let entered = Arc::new(Notify::new());
    let mut model = ScriptedModel::new(turns);
    model.gate = Some(gate.clone());
    model.entered = Some(entered.clone());
    (Arc::new(model), gate, entered)
}

#[tokio::test]
async fn steer_mid_run_is_consumed_by_next_request() {
    let temp = TempDir::new().expect("temp");
    let (model, _gate, entered) = gated_model(vec![text_turn("回答 1"), text_turn("回答 2")]);
    let (runtime, handle) = assemble(&temp, model.clone());

    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "开始".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    entered.notified().await;

    // Steering while streaming: accepted immediately and queued.
    let reply = handle
        .send_command(AgentCommand::Steer {
            text: "改成写一份报告".to_string(),
            images: Vec::new(),
        })
        .await;
    assert!(reply.ok, "steer accepted: {:?}", reply.error);
    let snap = handle.snapshot().await;
    assert_eq!(snap.steering_queue, vec!["改成写一份报告".to_string()]);

    model.release();
    let mut events = handle.subscribe_events();
    collect_until_end(&mut events).await;

    let texts = model.request_texts();
    assert!(
        texts.iter().any(|t| t.contains("改成写一份报告")),
        "steer text missing from model requests: {texts:?}"
    );

    runtime.shutdown().await;
}

#[tokio::test]
async fn follow_up_mid_run_is_consumed_when_agent_would_stop() {
    let temp = TempDir::new().expect("temp");
    let (model, _gate, entered) = gated_model(vec![text_turn("回答 1"), text_turn("回答 2")]);
    let (runtime, handle) = assemble(&temp, model.clone());

    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "开始".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    entered.notified().await;

    let reply = handle
        .send_command(AgentCommand::FollowUp {
            text: "再总结一下要点".to_string(),
        })
        .await;
    assert!(reply.ok, "follow-up accepted: {:?}", reply.error);
    let snap = handle.snapshot().await;
    assert_eq!(snap.follow_up_queue, vec!["再总结一下要点".to_string()]);

    model.release();
    let mut events = handle.subscribe_events();
    collect_until_end(&mut events).await;

    let texts = model.request_texts();
    assert!(
        texts.iter().any(|t| t.contains("再总结一下要点")),
        "follow-up text missing from model requests: {texts:?}"
    );

    runtime.shutdown().await;
}

#[tokio::test]
async fn removed_queued_message_is_never_sent() {
    let temp = TempDir::new().expect("temp");
    let (model, _gate, entered) = gated_model(vec![text_turn("回答 1"), text_turn("回答 2")]);
    let (runtime, handle) = assemble(&temp, model.clone());

    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "开始".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    entered.notified().await;

    handle
        .send_command(AgentCommand::Steer {
            text: "被撤回的纠正".to_string(),
            images: Vec::new(),
        })
        .await;
    handle
        .send_command(AgentCommand::FollowUp {
            text: "被撤回的跟进".to_string(),
        })
        .await;

    let reply = handle
        .send_command(AgentCommand::RemoveQueuedMessage {
            queue_kind: QueueKind::Steer,
            index: 0,
        })
        .await;
    assert!(reply.ok, "remove steer: {:?}", reply.error);
    let reply = handle
        .send_command(AgentCommand::RemoveQueuedMessage {
            queue_kind: QueueKind::FollowUp,
            index: 0,
        })
        .await;
    assert!(reply.ok, "remove follow-up: {:?}", reply.error);

    let snap = handle.snapshot().await;
    assert!(snap.steering_queue.is_empty());
    assert!(snap.follow_up_queue.is_empty());

    model.release();
    let mut events = handle.subscribe_events();
    collect_until_end(&mut events).await;

    let texts = model.request_texts().join("\n");
    assert!(!texts.contains("被撤回的纠正"));
    assert!(!texts.contains("被撤回的跟进"));

    runtime.shutdown().await;
}
