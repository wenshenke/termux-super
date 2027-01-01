//! U19: external subprocess extension protocol — handshake, streamed
//! `tool_update` notifications, final result, crash recovery, restart / disable.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_core::tools::ToolInvocation;
use agent_protocol::AgentEventPayload;
use extension_host::external::{ExternalConfig, ExternalExtensionManager};
use extension_host::services::HostServices;
use tempfile::TempDir;

fn write_fixture(root: &Path, name: &str, fixture: &str, manifest: serde_json::Value) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::copy(
        PathBuf::from("tests/fixtures").join(fixture),
        dir.join(fixture),
    )
    .unwrap();
    fs::write(
        dir.join("extension.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
}

fn test_config(root: &Path) -> ExternalConfig {
    ExternalConfig {
        root_dir: root.to_path_buf(),
        env: Default::default(),
        python_bin: None,
    }
}

fn services_with_sink() -> (Arc<common::MockEventSink>, Arc<HostServices>) {
    let sink = Arc::new(common::MockEventSink::new());
    let mut services = common::test_services();
    services.events = sink.clone();
    (sink, Arc::new(services))
}

#[tokio::test]
async fn echo_extension_handshake_streaming_updates_and_result() {
    let tmp = TempDir::new().unwrap();
    let manifest = serde_json::json!({
        "name": "echo_ext",
        "entry": {"command": "python3", "args": ["echo_ext.py"]},
        "enabled": true,
        "timeoutMs": 5000,
        "maxRestarts": 1,
        "restartBackoffMs": 20,
        "env": {}
    });
    write_fixture(tmp.path(), "echo_ext", "echo_ext.py", manifest);

    let (_sink, services) = services_with_sink();
    let manager = Arc::new(ExternalExtensionManager::new(
        test_config(tmp.path()),
        services,
    ));
    manager
        .clone()
        .discover_and_initialize()
        .await
        .expect("discover");

    let status = manager.status().await;
    let echo = status
        .iter()
        .find(|s| s.name == "echo_ext")
        .expect("echo status");
    assert_eq!(echo.status, "online");
    assert!(echo.tools.iter().any(|t| t == "echo"));

    let ctx = common::test_tool_context(Arc::new(common::MockShellRunner));
    let inv = ToolInvocation {
        call_id: "c1".to_string(),
        name: "echo".to_string(),
        arguments: serde_json::json!({ "text": "hello" }),
    };
    let result = manager.invoke("echo", inv, &ctx).await;
    assert!(result.text_of().contains("echo: hello"));

    let updates = _sink
        .recorded()
        .iter()
        .filter(|e| matches!(e, AgentEventPayload::ToolExecutionUpdate { .. }))
        .count();
    assert_eq!(
        updates, 2,
        "expected two streamed tool_update notifications"
    );
}

#[tokio::test]
async fn crash_extension_marks_offline_and_errors_fast() {
    let tmp = TempDir::new().unwrap();
    let manifest = serde_json::json!({
        "name": "crash_ext",
        "entry": {"command": "python3", "args": ["crash_ext.py"]},
        "enabled": true,
        "timeoutMs": 3000,
        "maxRestarts": 0,
        "restartBackoffMs": 20,
        "env": {}
    });
    write_fixture(tmp.path(), "crash_ext", "crash_ext.py", manifest);

    let (_sink, services) = services_with_sink();
    let manager = Arc::new(ExternalExtensionManager::new(
        test_config(tmp.path()),
        services,
    ));
    manager
        .clone()
        .discover_and_initialize()
        .await
        .expect("discover");

    // Wait for the crash to be detected by the read loop.
    let start = std::time::Instant::now();
    let offline = loop {
        let status = manager.status().await;
        if let Some(s) = status.iter().find(|s| s.name == "crash_ext") {
            if s.status == "offline" {
                break true;
            }
        }
        if start.elapsed() > Duration::from_secs(3) {
            break false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(offline, "crash extension should transition to offline");

    // A call to a missing tool returns an error quickly, never hangs.
    let ctx = common::test_tool_context(Arc::new(common::MockShellRunner));
    let inv = ToolInvocation {
        call_id: "c2".to_string(),
        name: "ghost".to_string(),
        arguments: serde_json::json!({}),
    };
    let result = manager.invoke("ghost", inv, &ctx).await;
    assert!(result.is_error);
}

#[tokio::test]
async fn restart_and_disable_external_extension() {
    let tmp = TempDir::new().unwrap();
    let manifest = serde_json::json!({
        "name": "echo_ext",
        "entry": {"command": "python3", "args": ["echo_ext.py"]},
        "enabled": true,
        "timeoutMs": 5000,
        "maxRestarts": 1,
        "restartBackoffMs": 20,
        "env": {}
    });
    write_fixture(tmp.path(), "echo_ext", "echo_ext.py", manifest);

    let (_sink, services) = services_with_sink();
    let manager = Arc::new(ExternalExtensionManager::new(
        test_config(tmp.path()),
        services,
    ));
    manager
        .clone()
        .discover_and_initialize()
        .await
        .expect("discover");

    manager.clone().restart("echo_ext").await.expect("restart");
    let status = manager.status().await;
    assert!(status
        .iter()
        .any(|s| s.name == "echo_ext" && s.status == "online"));

    manager.disable("echo_ext").await.expect("disable");
    let status = manager.status().await;
    assert!(status
        .iter()
        .any(|s| s.name == "echo_ext" && s.status == "disabled"));

    // Disabled extension tools error out instead of hanging.
    let ctx = common::test_tool_context(Arc::new(common::MockShellRunner));
    let inv = ToolInvocation {
        call_id: "c3".to_string(),
        name: "echo".to_string(),
        arguments: serde_json::json!({ "text": "x" }),
    };
    let result = manager.invoke("echo", inv, &ctx).await;
    assert!(result.is_error);
}
