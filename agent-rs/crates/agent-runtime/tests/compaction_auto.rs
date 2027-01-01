//! Threshold-driven automatic compaction: a small context window plus a low
//! threshold ratio makes `prepare_next_turn` compact before the next turn in
//! the same run, persisting a compaction entry and emitting the event pair.

use std::fs;
use std::sync::Arc;

use agent_core::model::{ModelClient, ModelResolver};
use agent_core::LocalShellRunner;
use agent_protocol::AgentCommand;
use agent_protocol::AgentEventPayload;
use agent_runtime::{
    AgentRuntime, ModelsBackend, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;
use tempfile::TempDir;
use tokio::sync::Notify;

mod common;

use common::{collect_until_end, text_turn, MockResolver, ScriptedModel};

#[tokio::test]
async fn low_threshold_triggers_auto_compaction_before_next_turn() {
    let temp = TempDir::new().expect("temp");
    let paths = AgentPaths::new(temp.path().to_path_buf());
    fs::create_dir_all(paths.root()).expect("root");

    // Low threshold ratio so the tiny mock window trips auto-compaction; keep
    // only a few recent tokens so the planner actually drops older messages.
    fs::write(
        paths.settings_path(),
        serde_json::json!({
            "compactionThresholdRatio": 0.05,
            "keepRecentTokensOnCompact": 10
        })
        .to_string(),
    )
    .expect("settings.json");

    let gate = Arc::new(Notify::new());
    let entered = Arc::new(Notify::new());
    let mut model = ScriptedModel::new(vec![
        text_turn(
            "第一轮回答：这是一段足够长的中文内容，用来让上下文估算的 token 数越过自动压缩阈值。",
        ),
        text_turn("第二轮回答：压缩完成后的接续回答。"),
    ]);
    model.summary_turn = Some(text_turn("摘要：要点 A、要点 B"));
    model.gate = Some(gate.clone());
    model.entered = Some(entered.clone());
    let model = Arc::new(model);

    let resolver = Arc::new(MockResolver::new("mock", "mock-model", 64, 1_024));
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

    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "请完整分析这份较长的需求文档，并给出一份可行的实施方案与风险提示清单。"
                .to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    entered.notified().await;

    // Mid-run follow-up keeps the run alive; after the first turn the outer
    // loop consumes it, so the second inner turn's `prepare_next_turn` trips
    // the low threshold and compacts automatically.
    let reply = handle
        .send_command(AgentCommand::FollowUp {
            text: "继续".to_string(),
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);

    model.release();
    let mut events = handle.subscribe_events();
    let events = collect_until_end(&mut events).await;

    // ---- event pair -----------------------------------------------------
    let saw_auto_start = events.iter().any(|e| {
        matches!(
            e.payload,
            AgentEventPayload::CompactionStart {
                reason: agent_protocol::CompactionReason::Auto
            }
        )
    });
    let mut saw_end = false;
    let mut summary: Option<String> = None;
    for e in &events {
        if let AgentEventPayload::CompactionEnd {
            summary: Some(s), ..
        } = &e.payload
        {
            saw_end = true;
            summary = Some(s.clone());
        }
    }
    assert!(saw_auto_start, "auto CompactionStart missing");
    assert!(saw_end, "CompactionEnd missing");
    assert!(
        summary.as_deref().unwrap_or_default().contains("要点"),
        "summary carried the compressed text: {summary:?}"
    );

    // ---- session JSONL compaction entry --------------------------------
    let snapshot = handle.snapshot().await;
    let file = snapshot.session_file_path.expect("session file");
    let text = fs::read_to_string(&file).expect("session file");
    let compaction_entries = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v.get("type").and_then(|t| t.as_str()) == Some("compaction"))
        .count();
    assert!(compaction_entries >= 1, "no compaction entry in JSONL");

    // ---- snapshot shows the compaction divider --------------------------
    let has_divider = snapshot
        .messages
        .iter()
        .any(|m| matches!(m, agent_protocol::UiMessage::CompactionDivider { .. }));
    assert!(has_divider, "compaction divider missing from snapshot");

    runtime.shutdown().await;
}
