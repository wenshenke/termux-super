//! §13.2 shell runner / bash tool专项 tests: truncation + spill, background
//! process anti-hang, process-group kill on timeout, and UTF-8 multibyte boundary.

mod common;

use agent_core::shell::LocalShellRunner;
use agent_core::tools::bash::BashTool;
use agent_core::tools::{Tool, ToolInvocation};
use bridge_api::{ShellRequest, ShellRunner};
use common::make_tool_context;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

async fn run_direct(command: &str, timeout_secs: Option<u64>) -> (String, bridge_api::ShellOutput) {
    let out = Arc::new(Mutex::new(String::new()));
    let captured = out.clone();
    let on_output: bridge_api::OutputCallback = Arc::new(move |chunk: &str| {
        captured.lock().unwrap().push_str(chunk);
    });
    let runner = LocalShellRunner;
    let request = ShellRequest {
        command: command.into(),
        workdir: None,
        timeout_secs,
        env: BTreeMap::new(),
        shell_path: None,
        cancel: CancellationToken::new(),
    };
    let result = runner.run(request, on_output).await.unwrap();
    let text = out.lock().unwrap().clone();
    (text, result)
}

#[tokio::test]
async fn plain_command_exits_zero_and_merges_stderr() {
    let (output, result) = run_direct("echo out; echo err >&2", None).await;
    assert!(result.success, "{:?}", result);
    assert!(output.contains("out"));
    assert!(output.contains("err"), "stderr merged into stdout");
}

#[tokio::test]
async fn utf8_multibyte_boundary_is_not_torn() {
    let (output, result) = run_direct("printf '%s' '你好，世界🎉🦀🚀中文混合'", None).await;
    assert!(result.success, "{:?}", result);
    assert!(
        !output.contains('\u{FFFD}'),
        "no replacement character: {output}"
    );
    assert!(output.contains("你好，世界🎉🦀🚀中文混合"));
}

#[tokio::test]
async fn background_child_does_not_hang_the_runner() {
    let start = std::time::Instant::now();
    let (output, result) = run_direct("sleep 300 & echo started", None).await;
    let elapsed = start.elapsed();
    assert!(output.contains("started"));
    assert!(
        elapsed.as_secs() < 3,
        "must return after the grace period, not hang for 300s"
    );
    assert!(
        result.background_warning.is_some(),
        "background handle warning set"
    );
}

#[tokio::test]
async fn timeout_kills_process_group() {
    let (_output, result) = run_direct("sleep 300", Some(2)).await;
    assert!(result.timed_out);
    assert!(!result.cancelled);
    assert_eq!(result.exit_code, 128 + 15, "128 + SIGTERM");
}

#[tokio::test]
async fn bash_tool_truncation_spills_full_output() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = BashTool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "seq 1 10000"}),
            },
            &ctx,
        )
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    let details = res.details.as_ref().unwrap();
    assert!(
        details["truncated"].as_bool().unwrap(),
        "window overflow flagged"
    );
    let spill = details["fullOutputPath"]
        .as_str()
        .expect("spill path present");
    let on_disk = std::fs::read_to_string(spill).unwrap();
    let expected: String = (1..=10_000).map(|n| format!("{n}\n")).collect();
    assert_eq!(on_disk, expected, "spill file holds the complete stream");
    assert!(res.text_of().len() <= 50 * 1024 + 2000);
}

#[tokio::test]
async fn bash_tool_small_output_does_not_spill() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = BashTool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "seq 1 10"}),
            },
            &ctx,
        )
        .await;
    assert!(!res.is_error, "{}", res.text_of());
    assert!(!res.details.as_ref().unwrap()["truncated"]
        .as_bool()
        .unwrap());
    assert!(res.details.as_ref().unwrap()["fullOutputPath"].is_null());
}

#[tokio::test]
async fn bash_tool_nonzero_exit_is_error_but_keeps_output() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = make_tool_context(tmp.path().to_str().unwrap(), false);
    let res = BashTool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "echo visible; exit 3"}),
            },
            &ctx,
        )
        .await;
    assert!(res.is_error);
    assert!(res.text_of().contains("visible"));
}
