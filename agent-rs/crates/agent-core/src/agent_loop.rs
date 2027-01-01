//! The Pi-compatible two-level agent loop (design 4.3).
//!
//! Public entry points (frozen contract):
//! - [`run_agent_loop`]: start a new run with initial prompt message(s).
//! - [`run_agent_loop_continue`]: continue an existing context without adding
//!   a new prompt (retry after error / manual "continue").
//!
//! Behavioural requirements are covered by the U01-U17 test matrix (design
//! 13.1) which lives in `agent-core/tests/`.

use std::collections::HashSet;
use std::sync::Arc;

use futures::future::join_all;
use tokio_util::sync::CancellationToken;

use agent_protocol::{
    AgentEventPayload, AgentMessage, AssistantDelta, ExecutionMode, StopReason, ToolCallRef,
    ToolResultPayload, Usage,
};

use crate::context::{AgentContext, AgentLoopConfig, AgentRunState};
use crate::convert::{build_tools, convert_to_llm};
use crate::declarations::{declare_tool_changes, declared_names_from_transcript};
use crate::events::to_ui;
use crate::hooks::{BeforeToolCallDecision, HookError, TurnDecision};
use crate::model::{ModelError, ModelRequest, ResolvedModel};
use crate::prompt::compose_system_prompt;
use crate::schema::validate;
use crate::tools::{ToolInvocation, ToolUpdate, UpdateEmitter};

/// Result of one loop run.
#[derive(Debug, Clone)]
pub struct AgentLoopOutcome {
    /// Messages produced during this run (assistant messages, tool results,
    /// runtime system declarations and injected user/steering messages), in
    /// the order they were appended to the context.
    pub new_messages: Vec<AgentMessage>,
    /// Stop reason of the last assistant message of the run, if any.
    pub stop_reason: Option<StopReason>,
    /// Fatal error that ended the run (also reported via an `Error` event).
    pub error: Option<String>,
}

/// Start a run by appending `prompts` to the context and entering the loop.
///
/// Steps (design 4.3.1.1):
/// 1. seed the declared-tool set from the initial active set (the first
///    request carries the full active set via the top-level `tools` parameter,
///    so no initial `toolsAdded` system message is emitted);
/// 2. append prompts to `context.messages` and `new_messages`;
/// 3. emit `agent_start`, `turn_start`, and `message_start`/`message_end` for
///    each initial message;
/// 4. run the loop body (inner/outer loops, steering/follow-up queues,
///    streaming, tool execution, hooks, `agent_end`).
pub async fn run_agent_loop(
    context: &mut AgentContext,
    prompts: Vec<AgentMessage>,
    config: &AgentLoopConfig,
    cancel: CancellationToken,
) -> AgentLoopOutcome {
    let mut state = match initial_state(config).await {
        Ok(state) => state,
        Err(e) => {
            config.events.emit(AgentEventPayload::Error {
                scope: agent_protocol::ErrorScope::Provider,
                message: e.message.clone(),
            });
            return AgentLoopOutcome {
                new_messages: Vec::new(),
                stop_reason: Some(StopReason::Error),
                error: Some(e.message),
            };
        }
    };

    if let Err(e) = config.hooks.before_agent_start(context, &mut state).await {
        config.events.emit(AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Extension,
            message: e.message.clone(),
        });
        return AgentLoopOutcome {
            new_messages: Vec::new(),
            stop_reason: Some(StopReason::Error),
            error: Some(e.message),
        };
    }

    let declared: HashSet<String> = context.active_tool_names().into_iter().collect();

    for prompt in &prompts {
        context.messages.push(prompt.clone());
    }

    config.events.emit(AgentEventPayload::AgentStart);
    config
        .events
        .emit(AgentEventPayload::TurnStart { turn_index: 0 });
    for prompt in &prompts {
        emit_message(config, prompt);
    }

    let new_messages = prompts.clone();
    let mut this = Loop {
        ctx: context,
        config,
        cancel,
        state,
        new_messages,
        declared,
        pending: config.queues.pop_steering(),
        has_more: true,
        explicit_continuation: false,
        last_completed: false,
        agent_end_emitted: false,
        outcome_error: None,
        last_stop: None,
    };
    this.run().await;
    this.into_outcome()
}

/// Continue a run from the existing context (design 4.3.1.2).
///
/// Entry validation: an empty context, or a context whose last message is an
/// `Assistant` message, is an immediate error (no message is appended).
pub async fn run_agent_loop_continue(
    context: &mut AgentContext,
    config: &AgentLoopConfig,
    cancel: CancellationToken,
) -> AgentLoopOutcome {
    if context.messages.is_empty() {
        let msg = "上下文为空，无法继续。";
        config.events.emit(AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Session,
            message: msg.to_string(),
        });
        return AgentLoopOutcome {
            new_messages: Vec::new(),
            stop_reason: Some(StopReason::Error),
            error: Some(msg.to_string()),
        };
    }
    if matches!(
        context.messages.last(),
        Some(AgentMessage::Assistant { .. })
    ) {
        let msg =
            "最后一条消息是 assistant 消息，不能直接续跑；请等待模型返回 toolResult 或 user 消息。";
        config.events.emit(AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Session,
            message: msg.to_string(),
        });
        return AgentLoopOutcome {
            new_messages: Vec::new(),
            stop_reason: Some(StopReason::Error),
            error: Some(msg.to_string()),
        };
    }

    let mut state = match initial_state(config).await {
        Ok(state) => state,
        Err(e) => {
            config.events.emit(AgentEventPayload::Error {
                scope: agent_protocol::ErrorScope::Provider,
                message: e.message.clone(),
            });
            return AgentLoopOutcome {
                new_messages: Vec::new(),
                stop_reason: Some(StopReason::Error),
                error: Some(e.message),
            };
        }
    };

    if let Err(e) = config.hooks.before_agent_start(context, &mut state).await {
        config.events.emit(AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Extension,
            message: e.message.clone(),
        });
        return AgentLoopOutcome {
            new_messages: Vec::new(),
            stop_reason: Some(StopReason::Error),
            error: Some(e.message),
        };
    }

    // Active tools are already carried via the top-level `tools` parameter, so
    // seed the declared set with them (mirroring a fresh run); only subsequent
    // changes produce incremental system declaration messages.
    let declared: HashSet<String> = context
        .active_tool_names()
        .into_iter()
        .chain(declared_names_from_transcript(&context.messages))
        .collect();

    config.events.emit(AgentEventPayload::AgentStart);
    config
        .events
        .emit(AgentEventPayload::TurnStart { turn_index: 0 });

    let mut this = Loop {
        ctx: context,
        config,
        cancel,
        state,
        new_messages: Vec::new(),
        declared,
        pending: config.queues.pop_steering(),
        has_more: true,
        explicit_continuation: false,
        last_completed: false,
        agent_end_emitted: false,
        outcome_error: None,
        last_stop: None,
    };
    this.run().await;
    this.into_outcome()
}

async fn initial_state(config: &AgentLoopConfig) -> Result<AgentRunState, ModelError> {
    let resolved = config
        .model_resolver
        .resolve(&config.provider, &config.model_id)
        .await?;
    Ok(AgentRunState {
        provider: config.provider.clone(),
        model_id: config.model_id.clone(),
        thinking_level: config.thinking_level,
        resolved_model: resolved,
        last_usage: None,
        turn_index: 0,
    })
}

/// Owned copy of a tool call, decoupled from the assistant message borrow.
#[derive(Clone)]
struct OwnedCall {
    id: String,
    name: String,
    arguments_json: String,
}

impl<'a> From<ToolCallRef<'a>> for OwnedCall {
    fn from(call: ToolCallRef<'a>) -> Self {
        Self {
            id: call.id.to_string(),
            name: call.name.to_string(),
            arguments_json: call.arguments_json.to_string(),
        }
    }
}

/// Internal loop state shared across turns.
struct Loop<'a> {
    ctx: &'a mut AgentContext,
    config: &'a AgentLoopConfig,
    cancel: CancellationToken,
    state: AgentRunState,
    new_messages: Vec<AgentMessage>,
    declared: HashSet<String>,
    pending: Vec<AgentMessage>,
    has_more: bool,
    explicit_continuation: bool,
    last_completed: bool,
    agent_end_emitted: bool,
    outcome_error: Option<String>,
    last_stop: Option<StopReason>,
}

enum StreamOutcome {
    Ok(AgentMessage),
    Fail { message: String, stop: StopReason },
}

impl<'a> Loop<'a> {
    async fn run(&mut self) {
        loop {
            // Inner loop: keep going while there are tool calls or pending messages.
            while self.has_more || !self.pending.is_empty() {
                self.inner_turn().await;
                if self.outcome_error.is_some() {
                    break;
                }
                if self.cancel.is_cancelled() {
                    break;
                }
                if matches!(
                    self.last_stop,
                    Some(StopReason::Error | StopReason::Aborted)
                ) {
                    break;
                }
            }
            if self.outcome_error.is_some() {
                break;
            }
            if self.cancel.is_cancelled()
                || matches!(
                    self.last_stop,
                    Some(StopReason::Error | StopReason::Aborted)
                )
            {
                break;
            }

            // Inner loop exited: pull follow-up tasks before deciding to stop.
            let follow_ups = self.config.queues.pop_follow_up();
            if !follow_ups.is_empty() {
                self.pending = follow_ups;
                self.has_more = false;
                continue;
            }
            if self.explicit_continuation {
                self.explicit_continuation = false;
                self.has_more = false;
                continue;
            }
            break;
        }
        self.finish_run();
    }

    async fn inner_turn(&mut self) {
        // Step 1: prepare next turn (not the first one).
        if self.last_completed {
            let len_before = self.ctx.messages.len();
            if let Err(e) = self
                .config
                .hooks
                .prepare_next_turn(self.ctx, &mut self.state, &self.cancel)
                .await
            {
                return self.fail_hook(e);
            }
            let prepared: Vec<AgentMessage> = self.ctx.messages.drain(len_before..).collect();
            self.pending.extend(prepared);
            self.state.turn_index += 1;
            self.config.events.emit(AgentEventPayload::TurnStart {
                turn_index: self.state.turn_index,
            });
        }

        // Step 2: incremental tool declarations, then announce pending messages.
        declare_tool_changes(self.ctx, &mut self.pending, &mut self.declared);
        let pending = std::mem::take(&mut self.pending);
        for msg in &pending {
            emit_message(self.config, msg);
            self.ctx.messages.push(msg.clone());
            self.new_messages.push(msg.clone());
        }

        // Step 3: last chance to adjust the request.
        if let Err(e) = self
            .config
            .hooks
            .prepare_request(self.ctx, &mut self.state)
            .await
        {
            return self.fail_hook(e);
        }

        // Step 4: stream the assistant response.
        let mut assistant = match self.stream_assistant().await {
            StreamOutcome::Ok(msg) => msg,
            StreamOutcome::Fail { message, stop } => {
                self.last_stop = Some(stop);
                self.outcome_error = Some(message.clone());
                self.config.events.emit(AgentEventPayload::Error {
                    scope: agent_protocol::ErrorScope::Provider,
                    message,
                });
                self.finish_turn(None, Vec::new());
                return;
            }
        };

        let stop_reason = assistant_stop_reason(&assistant);

        // Step 5: error / aborted finish immediately.
        if matches!(stop_reason, Some(StopReason::Error | StopReason::Aborted)) {
            self.last_stop = stop_reason;
            self.finish_turn(Some(assistant.clone()), Vec::new());
            return;
        }

        // Step 6: tool calls.
        let calls: Vec<OwnedCall> = assistant
            .tool_calls()
            .into_iter()
            .map(OwnedCall::from)
            .collect();
        let mut tool_results: Vec<AgentMessage> = Vec::new();
        let mut executed = false;
        let mut all_terminate = true;

        if !calls.is_empty() {
            let payloads = if matches!(stop_reason, Some(StopReason::Length)) {
                // Truncation protection: never execute incomplete arguments.
                calls
                    .iter()
                    .map(|call| {
                        (
                            ToolResultPayload::error(
                                "因输出达到 token 上限被截断，本次工具调用参数可能不完整，已全部取消执行，请缩小单次写入范围后重新发起。",
                                None,
                            ),
                            invocation_for(call),
                        )
                    })
                    .collect()
            } else {
                self.execute_batch(&calls).await
            };

            executed = true;
            for (payload, invocation) in &payloads {
                let msg = AgentMessage::ToolResult {
                    tool_call_id: invocation.call_id.clone(),
                    tool_name: invocation.name.clone(),
                    content: payload.content.clone(),
                    is_error: payload.is_error,
                    details: payload.details.clone(),
                    timestamp: agent_protocol::now_ms(),
                };
                self.ctx.messages.push(msg.clone());
                self.new_messages.push(msg.clone());
                tool_results.push(msg);
                if !payload.terminate {
                    all_terminate = false;
                }
            }
        }

        let aborted = self.cancel.is_cancelled();
        if aborted {
            set_stop(&mut assistant, StopReason::Aborted);
            for m in self.ctx.messages.iter_mut().rev() {
                if let AgentMessage::Assistant { stop_reason, .. } = m {
                    *stop_reason = Some(StopReason::Aborted);
                    break;
                }
            }
            self.last_stop = Some(StopReason::Aborted);
        }
        self.has_more = executed && !all_terminate && !aborted;

        // Step 7: finish turn hook.
        let decision = self
            .config
            .hooks
            .finish_turn(self.ctx, &self.state, &assistant, &tool_results)
            .await;
        self.finish_turn(Some(assistant.clone()), tool_results);
        self.last_completed = true;

        match decision {
            TurnDecision::End => {
                self.has_more = false;
                self.explicit_continuation = false;
                return;
            }
            TurnDecision::Continue => self.explicit_continuation = false,
            TurnDecision::ContinueOnce => self.explicit_continuation = true,
        }

        // Re-pull steering after the turn.
        self.pending = self.config.queues.pop_steering();
        if self.has_more || !self.pending.is_empty() {
            self.explicit_continuation = false;
        }
    }

    async fn stream_assistant(&mut self) -> StreamOutcome {
        let system_prompt =
            compose_system_prompt(&self.config.prompt_parts, &self.ctx.active_declarations());

        let model = match self
            .config
            .model_resolver
            .resolve(&self.state.provider, &self.state.model_id)
            .await
        {
            Ok(m) => m,
            Err(e) => {
                return StreamOutcome::Fail {
                    message: e.message,
                    stop: StopReason::Error,
                };
            }
        };
        self.state.resolved_model = model.clone();

        let mut view: Vec<AgentMessage> = self.ctx.messages.clone();
        if let Err(e) = self
            .config
            .hooks
            .transform_context(&mut view, self.ctx)
            .await
        {
            return StreamOutcome::Fail {
                message: e.message,
                stop: StopReason::Error,
            };
        }

        let messages = convert_to_llm(&view, model.api, model.supports_images);
        let tools = build_tools(&self.ctx.active_declarations());

        let request = ModelRequest {
            model: model.clone(),
            system_prompt: Some(system_prompt),
            messages,
            tools,
            max_tokens: self.config.max_tokens,
            thinking_level: self.state.thinking_level,
            cancel: self.cancel.clone(),
        };

        let mut receiver = match self.config.model_client.stream(request).await {
            Ok(r) => r,
            Err(e) => {
                return StreamOutcome::Fail {
                    message: e.message,
                    stop: StopReason::Error,
                };
            }
        };

        let partial_id = uuid::Uuid::new_v4().to_string();
        let mut partial = empty_assistant(&model);
        self.config.events.emit(AgentEventPayload::MessageStart {
            message: to_ui(&partial),
        });

        loop {
            let event = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => None,
                item = receiver.recv() => item,
            };
            let Some(event) = event else { break };

            match event {
                AssistantDelta::Start | AssistantDelta::TextStart | AssistantDelta::TextEnd => {}
                AssistantDelta::TextDelta { delta } => {
                    push_text(&mut partial, &delta);
                    self.emit_update(&partial, &partial_id);
                }
                AssistantDelta::ThinkingStart | AssistantDelta::ThinkingEnd => {}
                AssistantDelta::ThinkingDelta { delta } => {
                    push_thinking(&mut partial, &delta);
                    self.emit_update(&partial, &partial_id);
                }
                AssistantDelta::ToolCallStart { index, id, name } => {
                    add_toolcall(&mut partial, index, id, name);
                    self.emit_update(&partial, &partial_id);
                }
                AssistantDelta::ToolCallDelta { index, delta } => {
                    append_toolcall_args(&mut partial, index, &delta);
                    self.emit_update(&partial, &partial_id);
                }
                AssistantDelta::ToolCallEnd { .. } => {}
                AssistantDelta::Done { message } => {
                    partial = message;
                    break;
                }
                AssistantDelta::Error { message, .. } => {
                    set_error(&mut partial, message, StopReason::Error);
                    break;
                }
            }
        }

        if self.cancel.is_cancelled() && assistant_stop_reason(&partial).is_none() {
            set_stop(&mut partial, StopReason::Aborted);
        }

        if let AgentMessage::Assistant { usage, .. } = &partial {
            self.state.last_usage = *usage;
        }
        self.last_stop = assistant_stop_reason(&partial);

        self.config.events.emit(AgentEventPayload::MessageEnd {
            message: to_ui(&partial),
        });
        self.ctx.messages.push(partial.clone());
        self.new_messages.push(partial.clone());
        StreamOutcome::Ok(partial)
    }

    async fn execute_batch(&self, calls: &[OwnedCall]) -> Vec<(ToolResultPayload, ToolInvocation)> {
        let all_parallel = calls.iter().all(|call| {
            self.ctx
                .tools
                .iter()
                .find(|t| t.declaration().name == call.name)
                .map(|t| t.declaration().execution_mode)
                .unwrap_or(ExecutionMode::Parallel)
                == ExecutionMode::Parallel
        });

        if all_parallel {
            let futures: Vec<_> = calls.iter().map(|c| self.execute_one(c.clone())).collect();
            join_all(futures).await
        } else {
            let mut out = Vec::with_capacity(calls.len());
            for call in calls {
                out.push(self.execute_one(call.clone()).await);
            }
            out
        }
    }

    async fn execute_one(&self, call: OwnedCall) -> (ToolResultPayload, ToolInvocation) {
        let invocation = invocation_for(&call);

        // Abort in flight: pair every call with an aborted result.
        if self.cancel.is_cancelled() {
            return (
                ToolResultPayload::error("工具调用已被取消。", None),
                invocation,
            );
        }

        let tool = self
            .ctx
            .tools
            .iter()
            .find(|t| t.declaration().name == call.name)
            .cloned();

        let parsed_args: serde_json::Value =
            serde_json::from_str(&call.arguments_json).unwrap_or(serde_json::Value::Null);

        let decision = self
            .config
            .hooks
            .before_tool_call(self.ctx, &invocation)
            .await;
        let proceed_args = match decision {
            None => parsed_args.clone(),
            Some(BeforeToolCallDecision::Proceed { arguments }) => arguments,
            Some(BeforeToolCallDecision::Cancel { reason }) => {
                return (
                    ToolResultPayload::error(format!("工具调用被取消：{reason}"), None),
                    invocation,
                );
            }
        };
        let mut invocation = invocation;
        invocation.arguments = proceed_args.clone();

        let Some(tool) = tool else {
            return (
                ToolResultPayload::error(format!("未知工具：{}", call.name), None),
                invocation,
            );
        };

        // Malformed arguments JSON: do not execute.
        if !call.arguments_json.trim().is_empty() && parsed_args.is_null() {
            return (
                ToolResultPayload::error("工具参数 JSON 解析失败，已跳过执行。", None),
                invocation,
            );
        }

        let decl = tool.declaration();
        if let Err(e) = validate(&proceed_args, &decl.parameters) {
            return (
                ToolResultPayload::error(format!("参数校验失败：{e}"), None),
                invocation,
            );
        }

        let child = self.cancel.child_token();
        let emitter = self.make_emitter(call.id.clone(), call.name.clone());
        let tool_ctx =
            self.config
                .tool_context(emitter, self.state.resolved_model.supports_images, child);

        self.config
            .events
            .emit(AgentEventPayload::ToolExecutionStart {
                tool_call_id: invocation.call_id.clone(),
                tool_name: invocation.name.clone(),
                args: invocation.arguments.clone(),
            });

        let tool_clone = tool.clone();
        let inv_clone = invocation.clone();
        let ctx_clone = tool_ctx.clone();
        let handle =
            tokio::task::spawn(async move { tool_clone.execute(inv_clone, &ctx_clone).await });

        let payload = match handle.await {
            Ok(p) => p,
            Err(join_err) => {
                let reason = if join_err.is_panic() {
                    "工具执行 panic，已隔离，进程未崩溃。"
                } else {
                    "工具任务中断。"
                };
                ToolResultPayload::error(reason, None)
            }
        };

        let mut payload = payload;
        if self.cancel.is_cancelled() {
            payload = ToolResultPayload::error("工具调用已被取消。", None);
        }
        self.config
            .hooks
            .after_tool_call(self.ctx, &invocation, &mut payload)
            .await;

        self.config
            .events
            .emit(AgentEventPayload::ToolExecutionEnd {
                tool_call_id: invocation.call_id.clone(),
                tool_name: invocation.name.clone(),
                result: payload.clone(),
            });

        (payload, invocation)
    }

    fn make_emitter(&self, call_id: String, tool_name: String) -> UpdateEmitter {
        let events = self.config.events.clone();
        UpdateEmitter::new(Arc::new(move |update: ToolUpdate| {
            events.emit(AgentEventPayload::ToolExecutionUpdate {
                tool_call_id: call_id.clone(),
                tool_name: tool_name.clone(),
                partial_result: update.partial,
            });
        }))
    }

    fn fail_hook(&mut self, e: HookError) {
        self.outcome_error = Some(e.message.clone());
        self.config.events.emit(AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Extension,
            message: e.message,
        });
        self.finish_turn(None, Vec::new());
    }

    fn finish_turn(&mut self, assistant: Option<AgentMessage>, tool_results: Vec<AgentMessage>) {
        let assistant_ui = assistant.as_ref().map(to_ui);
        let results_ui = tool_results.iter().map(to_ui).collect();
        self.config.events.emit(AgentEventPayload::TurnEnd {
            turn_index: self.state.turn_index,
            assistant_message: assistant_ui,
            tool_results: results_ui,
        });
    }

    fn finish_run(&mut self) {
        if self.agent_end_emitted {
            return;
        }
        self.agent_end_emitted = true;
        self.config.events.emit(AgentEventPayload::AgentEnd {
            new_messages: self.new_messages.iter().map(to_ui).collect(),
        });
    }

    fn emit_update(&self, partial: &AgentMessage, id: &str) {
        self.config.events.emit(AgentEventPayload::MessageUpdate {
            message: to_ui_id_local(partial, id),
            assistant_event: None,
        });
    }

    fn into_outcome(self) -> AgentLoopOutcome {
        AgentLoopOutcome {
            new_messages: self.new_messages,
            stop_reason: self.last_stop,
            error: self.outcome_error,
        }
    }
}

fn invocation_for(call: &OwnedCall) -> ToolInvocation {
    let arguments: serde_json::Value =
        serde_json::from_str(&call.arguments_json).unwrap_or(serde_json::Value::Null);
    ToolInvocation {
        call_id: call.id.clone(),
        name: call.name.clone(),
        arguments,
    }
}

fn empty_assistant(model: &ResolvedModel) -> AgentMessage {
    AgentMessage::Assistant {
        content: Vec::new(),
        api: Some(model.api.as_str().to_string()),
        provider: Some(model.provider.clone()),
        model: Some(model.model_id.clone()),
        usage: None,
        stop_reason: None,
        error_message: None,
        timestamp: agent_protocol::now_ms(),
    }
}

fn assistant_stop_reason(msg: &AgentMessage) -> Option<StopReason> {
    match msg {
        AgentMessage::Assistant { stop_reason, .. } => *stop_reason,
        _ => None,
    }
}

fn set_stop(msg: &mut AgentMessage, stop: StopReason) {
    if let AgentMessage::Assistant { stop_reason, .. } = msg {
        *stop_reason = Some(stop);
    }
}

fn set_error(msg: &mut AgentMessage, message: String, stop: StopReason) {
    if let AgentMessage::Assistant {
        stop_reason,
        error_message,
        ..
    } = msg
    {
        *stop_reason = Some(stop);
        *error_message = Some(message);
    }
}

fn push_text(msg: &mut AgentMessage, delta: &str) {
    let AgentMessage::Assistant { content, .. } = msg else {
        return;
    };
    if let Some(agent_protocol::AssistantContent::Text { text }) = content.last_mut() {
        text.push_str(delta);
        return;
    }
    content.push(agent_protocol::AssistantContent::Text {
        text: delta.to_string(),
    });
}

fn push_thinking(msg: &mut AgentMessage, delta: &str) {
    let AgentMessage::Assistant { content, .. } = msg else {
        return;
    };
    if let Some(agent_protocol::AssistantContent::Thinking { thinking, .. }) = content.last_mut() {
        thinking.push_str(delta);
        return;
    }
    content.push(agent_protocol::AssistantContent::Thinking {
        thinking: delta.to_string(),
        signature: None,
        redacted_data: None,
    });
}

fn add_toolcall(msg: &mut AgentMessage, index: usize, id: String, name: String) {
    let AgentMessage::Assistant { content, .. } = msg else {
        return;
    };
    content.push(agent_protocol::AssistantContent::ToolCall {
        id,
        name,
        arguments_json: String::new(),
        raw_arguments: None,
    });
    let _ = index;
}

fn append_toolcall_args(msg: &mut AgentMessage, index: usize, delta: &str) {
    let AgentMessage::Assistant { content, .. } = msg else {
        return;
    };
    // Slot index maps to the nth tool call block appended so far.
    let mut seen = 0usize;
    for block in content.iter_mut() {
        if let agent_protocol::AssistantContent::ToolCall { arguments_json, .. } = block {
            if seen == index {
                arguments_json.push_str(delta);
                return;
            }
            seen += 1;
        }
    }
}

fn emit_message(config: &AgentLoopConfig, msg: &AgentMessage) {
    config.events.emit(AgentEventPayload::MessageStart {
        message: to_ui(msg),
    });
    config.events.emit(AgentEventPayload::MessageEnd {
        message: to_ui(msg),
    });
}

fn to_ui_id_local(msg: &AgentMessage, id: &str) -> agent_protocol::UiMessage {
    crate::events::to_ui_id(msg, id)
}

/// Re-exported for tests / adapters: current token usage helper.
pub fn last_usage_of(state: &AgentRunState) -> Option<Usage> {
    state.last_usage
}
