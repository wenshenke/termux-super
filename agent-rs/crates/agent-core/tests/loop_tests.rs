//! Core two-level loop tests: U01–U07 (design 13.1).

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_core::agent_loop::{run_agent_loop, run_agent_loop_continue};
use agent_core::context::AgentContext;
use agent_core::hooks::{AgentLoopHooks, HookError};
use agent_core::queue::AgentQueues;
use agent_core::tools::Tool;
use agent_core::{ToolContext, ToolInvocation};
use agent_protocol::{
    AgentMessage, StopReason, ToolDeclaration, ToolResultContent, ToolResultPayload,
};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use common::*;

/// Records every model request's context view (transform_context hook).
#[derive(Default)]
struct Recorder {
    requests: Mutex<Vec<Vec<AgentMessage>>>,
}

#[async_trait]
impl AgentLoopHooks for Recorder {
    async fn transform_context(
        &self,
        messages: &mut Vec<AgentMessage>,
        _ctx: &AgentContext,
    ) -> Result<(), HookError> {
        self.requests.lock().unwrap().push(messages.clone());
        Ok(())
    }
}

fn steering_messages(ctx: &[AgentMessage]) -> Vec<String> {
    ctx.iter()
        .filter_map(|m| match m {
            AgentMessage::User { .. } => Some(m.plain_text()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn u01_basic_question_answer_event_order() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();

    let model = Arc::new(ScriptedModel {
        turns: vec![done_text("你好，有什么可以帮忙？")],
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);

    let mut ctx = make_context(&cwd);
    let outcome = run_agent_loop(
        &mut ctx,
        vec![user_text("hi")],
        &config,
        CancellationToken::new(),
    )
    .await;

    let types = events.types();
    assert_eq!(types.first(), Some(&"agentStart"));
    let ti = types.iter().position(|t| *t == "turnStart").unwrap();
    assert!(ti > 0);
    assert_eq!(
        events.count("agentEnd"),
        1,
        "agent_end must be emitted exactly once"
    );
    assert!(outcome.error.is_none());
    assert!(matches!(outcome.stop_reason, Some(StopReason::Stop)));
    assert!(ctx
        .messages
        .iter()
        .any(|m| matches!(m, AgentMessage::Assistant { .. })));
}

#[tokio::test]
async fn u02_single_tool_call_then_finish() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();

    let turns = vec![
        toolcall_script(
            vec![ToolCallSpec {
                id: "c1".into(),
                name: "bash".into(),
                arguments: r#"{"command":"echo hello-ok"}"#.into(),
            }],
            StopReason::ToolUse,
        ),
        done_text("完成"),
    ];
    let model = Arc::new(ScriptedModel {
        turns,
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);

    let mut ctx = make_context(&cwd);
    let outcome = run_agent_loop(
        &mut ctx,
        vec![user_text("跑一下")],
        &config,
        CancellationToken::new(),
    )
    .await;

    assert!(outcome.error.is_none());
    assert_eq!(events.count("turnEnd"), 2, "one tool turn + one final turn");
    let tool_result = ctx
        .messages
        .iter()
        .find(|m| matches!(m, AgentMessage::ToolResult { .. }))
        .expect("tool result must be in context");
    assert!(tool_result.plain_text().contains("hello-ok"));
}

#[tokio::test]
async fn u03_steering_consumed_one_at_a_time() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();

    let turns = vec![
        toolcall_script(
            vec![ToolCallSpec {
                id: "c1".into(),
                name: "bash".into(),
                arguments: r#"{"command":"sleep 0.08 && echo ok"}"#.into(),
            }],
            StopReason::ToolUse,
        ),
        done_text("收到第一条插话"),
        done_text("收到第二条插话"),
    ];
    let model = Arc::new(ScriptedModel {
        turns,
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let recorder = Arc::new(Recorder::default());
    let mut config = make_config(
        model.clone(),
        resolver,
        queues.clone(),
        events.clone(),
        &cwd,
    );
    config.hooks = recorder.clone();

    let q = queues.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        q.push_steering(user_text("插话一"));
        q.push_steering(user_text("插话二"));
    });

    let mut ctx = make_context(&cwd);
    let outcome = run_agent_loop(
        &mut ctx,
        vec![user_text("开始")],
        &config,
        CancellationToken::new(),
    )
    .await;

    assert!(outcome.error.is_none());
    let requests = recorder.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    // Second turn: only the oldest steering message is injected.
    let second: Vec<String> = steering_messages(&requests[1]);
    assert!(second.iter().any(|s| s == "插话一"));
    assert!(
        !second.iter().any(|s| s == "插话二"),
        "one-at-a-time: the later steering must wait"
    );
    // Third turn: the remaining steering message arrives.
    let third: Vec<String> = steering_messages(&requests[2]);
    assert!(third.iter().any(|s| s == "插话二"));
}

#[tokio::test]
async fn u04_follow_up_triggers_outer_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();

    let turns = vec![done_text("第一件事做完"), done_text("后置任务做完")];
    let model = Arc::new(ScriptedModel {
        turns,
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    queues.push_follow_up(user_text("后置任务：整理日志"));
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);

    let mut ctx = make_context(&cwd);
    let outcome = run_agent_loop(
        &mut ctx,
        vec![user_text("开始")],
        &config,
        CancellationToken::new(),
    )
    .await;

    assert!(outcome.error.is_none());
    assert_eq!(
        events.count("turnEnd"),
        2,
        "follow-up keeps the agent running"
    );
    assert!(ctx
        .messages
        .iter()
        .any(|m| m.plain_text() == "后置任务：整理日志"));
}

#[tokio::test]
async fn u05_continue_entry_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();
    let model = Arc::new(ScriptedModel {
        turns: vec![done_text("继续")],
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);

    // Empty context.
    let mut empty = make_context(&cwd);
    let outcome = run_agent_loop_continue(&mut empty, &config, CancellationToken::new()).await;
    assert!(outcome.error.is_some());

    // Last message is an assistant message.
    let mut with_assistant = make_context(&cwd);
    with_assistant.messages.push(user_text("q"));
    with_assistant.messages.push(AgentMessage::Assistant {
        content: vec![],
        api: None,
        provider: None,
        model: None,
        usage: None,
        stop_reason: Some(StopReason::Stop),
        error_message: None,
        timestamp: agent_protocol::now_ms(),
    });
    let outcome =
        run_agent_loop_continue(&mut with_assistant, &config, CancellationToken::new()).await;
    assert!(outcome.error.is_some());

    // Last message is a user message: continues normally, no prompt appended.
    let mut with_user = make_context(&cwd);
    with_user.messages.push(user_text("上一轮结果"));
    let before = with_user.messages.len();
    let outcome = run_agent_loop_continue(&mut with_user, &config, CancellationToken::new()).await;
    assert!(outcome.error.is_none());
    assert_eq!(
        with_user.messages.len(),
        before + 1,
        "only the new assistant message is appended"
    );

    // Last message is a tool result: continues normally as well.
    let mut with_tool_result = make_context(&cwd);
    with_tool_result.messages.push(user_text("q"));
    with_tool_result.messages.push(AgentMessage::ToolResult {
        tool_call_id: "c1".into(),
        tool_name: "bash".into(),
        content: vec![ToolResultContent::Text { text: "ok".into() }],
        is_error: false,
        details: None,
        timestamp: agent_protocol::now_ms(),
    });
    let before = with_tool_result.messages.len();
    let outcome =
        run_agent_loop_continue(&mut with_tool_result, &config, CancellationToken::new()).await;
    assert!(outcome.error.is_none());
    assert_eq!(with_tool_result.messages.len(), before + 1);
}

#[tokio::test]
async fn u06_length_truncation_does_not_execute_write() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();
    let target = tmp.path().join("out.txt");
    let target_str = target.to_string_lossy().to_string();

    let turns = vec![
        toolcall_script(
            vec![ToolCallSpec {
                id: "c1".into(),
                name: "write".into(),
                arguments: format!(r#"{{"path":"{target_str}","content":"半截内容"}}"#),
            }],
            StopReason::Length,
        ),
        toolcall_script(
            vec![ToolCallSpec {
                id: "c2".into(),
                name: "write".into(),
                arguments: format!(r#"{{"path":"{target_str}","content":"完整内容"}}"#),
            }],
            StopReason::Stop,
        ),
    ];
    let model = Arc::new(ScriptedModel {
        turns,
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);

    let mut ctx = make_context(&cwd);
    let outcome = run_agent_loop(
        &mut ctx,
        vec![user_text("写文件")],
        &config,
        CancellationToken::new(),
    )
    .await;

    assert!(outcome.error.is_none());

    let results: Vec<&AgentMessage> = ctx
        .messages
        .iter()
        .filter(|m| matches!(m, AgentMessage::ToolResult { .. }))
        .collect();
    assert_eq!(results.len(), 2);
    // First batch: truncated toolCall produced an error result, nothing written.
    match results[0] {
        AgentMessage::ToolResult { is_error, .. } => assert!(is_error),
        _ => unreachable!(),
    }
    // The re-sent full write succeeds; the truncated partial content never persisted.
    assert!(target.exists(), "re-sent full write must succeed");
    let content = std::fs::read_to_string(&target).unwrap();
    assert_eq!(content, "完整内容");
    assert!(
        !content.contains("半截内容"),
        "truncated partial write must not be on disk"
    );
}

/// Tool that blocks until its child cancel token fires.
struct WaitTool;

#[async_trait]
impl Tool for WaitTool {
    fn declaration(&self) -> ToolDeclaration {
        ToolDeclaration {
            name: "wait".into(),
            label: "Wait".into(),
            description: "Blocks until cancelled.".into(),
            prompt_snippet: None,
            prompt_guidelines: vec![],
            parameters: serde_json::json!({"type": "object"}),
            exposure: agent_protocol::ToolExposure::Core,
            default_active: true,
            execution_mode: agent_protocol::ExecutionMode::Parallel,
            source: None,
        }
    }

    async fn execute(&self, _invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        ctx.cancel.cancelled().await;
        ToolResultPayload::text("已取消", None)
    }
}

#[tokio::test]
async fn u07_abort_cancels_running_tool_and_pairs_results() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().to_string();

    let turns = vec![toolcall_script(
        vec![ToolCallSpec {
            id: "c1".into(),
            name: "wait".into(),
            arguments: "{}".into(),
        }],
        StopReason::ToolUse,
    )];
    let model = Arc::new(ScriptedModel {
        turns,
        current: Default::default(),
    });
    let resolver = Arc::new(MockResolver {
        provider: "mock".into(),
        model_id: "m".into(),
    });
    let queues = Arc::new(AgentQueues::default());
    let events = Arc::new(EventCollector::default());
    let config = make_config(model.clone(), resolver, queues, events.clone(), &cwd);
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(WaitTool)];
    let mut ctx = make_context_with_tools(&cwd, tools);

    let cancel = CancellationToken::new();
    let cancel2 = cancel.clone();
    let start = Instant::now();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel2.cancel();
    });

    let outcome = run_agent_loop(&mut ctx, vec![user_text("阻塞任务")], &config, cancel).await;
    let elapsed = start.elapsed();

    assert!(outcome.error.is_none());
    assert!(
        elapsed.as_millis() < 200,
        "abort must return promptly (~100ms)"
    );
    assert!(matches!(outcome.stop_reason, Some(StopReason::Aborted)));

    // Every emitted tool call has a paired tool result.
    let calls: Vec<&AgentMessage> = ctx
        .messages
        .iter()
        .filter(|m| matches!(m, AgentMessage::Assistant { .. }))
        .collect();
    assert!(!calls.is_empty());
    let results: Vec<&AgentMessage> = ctx
        .messages
        .iter()
        .filter(|m| matches!(m, AgentMessage::ToolResult { .. }))
        .collect();
    assert_eq!(
        results.len(),
        1,
        "single toolCall paired with a single result"
    );
    assert_eq!(events.count("toolExecutionStart"), 1);
    assert_eq!(events.count("toolExecutionEnd"), 1);
}
