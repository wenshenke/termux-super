//! Resume round-trip: reopening the session file in a fresh runtime yields an
//! identical snapshot; the JSONL file is not rewritten; a follow-up prompt
//! appends after the original prefix.

use std::path::PathBuf;
use std::sync::Arc;

use agent_core::model::{ModelClient, ModelResolver};
use agent_core::LocalShellRunner;
use agent_protocol::AgentCommand;
use agent_runtime::{
    AgentRuntime, ModelsBackend, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;
use tempfile::TempDir;

mod common;

use common::{collect_until_end, text_turn, MockResolver, ScriptedModel};

fn assemble(
    temp: &TempDir,
    initial: Option<PathBuf>,
    turns: Vec<Vec<agent_protocol::AssistantDelta>>,
) -> (
    Arc<AgentRuntime>,
    agent_runtime::AgentSessionHandle,
    Arc<ScriptedModel>,
) {
    let paths = AgentPaths::new(temp.path().to_path_buf());
    let client = Arc::new(ScriptedModel::new(turns));
    let resolver = Arc::new(MockResolver::new("mock", "mock-model", 32_768, 4_096));
    let models = ModelsBackend {
        client: client.clone() as Arc<dyn ModelClient>,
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
        initial_session_file: initial,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    };
    let runtime = AgentRuntime::new(options).expect("runtime");
    let handle = runtime.handle();
    (runtime, handle, client)
}

fn read_lines(path: &str) -> Vec<String> {
    std::fs::read_to_string(path)
        .expect("session file")
        .lines()
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn resume_reproduces_snapshot_and_keeps_jsonl_prefix() {
    let temp = TempDir::new().expect("temp");

    // ---- first run ------------------------------------------------------
    let (runtime, handle, _model) = assemble(&temp, None, vec![text_turn("第一轮回答")]);
    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "你好".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let mut events = handle.subscribe_events();
    collect_until_end(&mut events).await;

    let snap_a = handle.snapshot().await;
    let file = snap_a.session_file_path.clone().expect("session file");
    let lines_a = read_lines(&file);
    assert!(!lines_a.is_empty());
    runtime.shutdown().await;

    // ---- reopen in a fresh runtime --------------------------------------
    let (runtime_b, handle_b, _model_b) = assemble(
        &temp,
        Some(PathBuf::from(&file)),
        vec![text_turn("第二轮回答")],
    );
    let snap_b = handle_b.snapshot().await;

    assert_eq!(snap_b.session_id, snap_a.session_id);
    assert_eq!(snap_b.provider, snap_a.provider);
    assert_eq!(snap_b.model_id, snap_a.model_id);
    // Message text and order match; seq/usage are normalized away.
    assert_eq!(snap_b.messages, snap_a.messages);

    // Opening must not rewrite or append garbage to the file.
    let lines_b = read_lines(&file);
    assert_eq!(lines_b, lines_a, "session file rewritten on resume");

    // ---- follow-up prompt appends after the prefix ---------------------
    let reply = handle_b
        .send_command(AgentCommand::Prompt {
            text: "再聊一句".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let mut events_b = handle_b.subscribe_events();
    collect_until_end(&mut events_b).await;

    let lines_c = read_lines(&file);
    assert!(
        lines_c.len() > lines_b.len(),
        "follow-up prompt must append entries"
    );
    assert_eq!(
        &lines_c[..lines_b.len()],
        lines_b.as_slice(),
        "original lines must stay a prefix"
    );

    runtime_b.shutdown().await;
}
