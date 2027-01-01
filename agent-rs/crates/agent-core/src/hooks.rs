//! Loop hooks, message queues and event sink contracts between the kernel
//! loop and its consumers (session runtime + extension host).

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use agent_protocol::{AgentEventPayload, AgentMessage};

use crate::context::{AgentContext, AgentRunState};

/// Error returned by a hook. Hook failures abort the current run with an
/// `Error` event instead of panicking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookError {
    pub message: String,
}

impl HookError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HookError {}

/// What the loop should do after a turn finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnDecision {
    /// Normal: stop the inner loop unless there are pending messages / tool calls.
    Continue,
    /// Stop the whole run immediately (after emitting `agent_end`).
    End,
    /// Run exactly one more turn even without tool calls or pending messages
    /// (explicit continuation, e.g. "keep going").
    ContinueOnce,
}

/// Decision returned by the `before_tool_call` hook.
#[derive(Debug, Clone, PartialEq)]
pub enum BeforeToolCallDecision {
    /// Execute the tool with (possibly modified) arguments.
    Proceed { arguments: Value },
    /// Do not execute the tool; synthesize an error tool result with `reason`.
    Cancel { reason: String },
}

/// Lifecycle / middleware hooks invoked by the kernel loop. All methods have
/// no-op defaults; the extension host overrides them to dispatch extension events.
#[async_trait]
pub trait AgentLoopHooks: Send + Sync {
    /// Right before a run starts (after the initial tool declaration, before
    /// `agent_start`). May adjust context / prompt.
    async fn before_agent_start(
        &self,
        _ctx: &mut AgentContext,
        _state: &mut AgentRunState,
    ) -> Result<(), HookError> {
        Ok(())
    }

    /// Called at the top of every turn after the first one (design 2 of 4.3.2).
    /// This is where automatic compaction and model switching happen. The hook
    /// may mutate context (messages, tools, system prompt) and run state.
    async fn prepare_next_turn(
        &self,
        _ctx: &mut AgentContext,
        _state: &mut AgentRunState,
        _cancel: &CancellationToken,
    ) -> Result<(), HookError> {
        Ok(())
    }

    /// Called right before building the model request; last chance to adjust
    /// system prompt / model / thinking level.
    async fn prepare_request(
        &self,
        _ctx: &mut AgentContext,
        _state: &mut AgentRunState,
    ) -> Result<(), HookError> {
        Ok(())
    }

    /// Non-destructive context transformation (extension `context` hook). Only
    /// affects the view sent to the model for this request.
    async fn transform_context(
        &self,
        _messages: &mut Vec<AgentMessage>,
        _ctx: &AgentContext,
    ) -> Result<(), HookError> {
        Ok(())
    }

    /// Called before each tool executes; may modify arguments or cancel the
    /// call. `None` means "proceed with the original arguments unchanged".
    async fn before_tool_call(
        &self,
        _ctx: &AgentContext,
        _call: &crate::tools::ToolInvocation,
    ) -> Option<BeforeToolCallDecision> {
        None
    }

    /// Called after each tool executed; may rewrite content / details / is_error.
    async fn after_tool_call(
        &self,
        _ctx: &AgentContext,
        _call: &crate::tools::ToolInvocation,
        _result: &mut agent_protocol::ToolResultPayload,
    ) {
    }

    /// Called after each turn finishes with its assistant message and tool
    /// results. Returning `TurnDecision::End` ends the run.
    async fn finish_turn(
        &self,
        _ctx: &AgentContext,
        _state: &AgentRunState,
        _assistant: &AgentMessage,
        _tool_results: &[AgentMessage],
    ) -> TurnDecision {
        TurnDecision::Continue
    }
}

/// No-op hooks used by tests and simple callers.
#[derive(Debug, Default)]
pub struct NoopHooks;

#[async_trait]
impl AgentLoopHooks for NoopHooks {}

/// Access to the steering / follow-up queues owned by the session runtime.
/// Implementations apply their queue mode (`one-at-a-time` vs `all`).
pub trait MessageQueues: Send + Sync {
    /// Pop the next steering message(s) to inject before the next model request.
    fn pop_steering(&self) -> Vec<AgentMessage>;
    /// Pop the next follow-up message(s) once the agent would otherwise stop.
    fn pop_follow_up(&self) -> Vec<AgentMessage>;
}

/// Empty queues.
#[derive(Debug, Default)]
pub struct NoopQueues;

impl MessageQueues for NoopQueues {
    fn pop_steering(&self) -> Vec<AgentMessage> {
        Vec::new()
    }
    fn pop_follow_up(&self) -> Vec<AgentMessage> {
        Vec::new()
    }
}

/// Sink receiving every event payload emitted by the loop. The session
/// runtime wraps each payload into an [`agent_protocol::AgentEvent`] envelope
/// (attaching the monotonic `seq`) and fans it out to subscribers.
pub trait EventSink: Send + Sync {
    fn emit(&self, payload: AgentEventPayload);
}

/// Sink that drops all events.
#[derive(Debug, Default)]
pub struct NoopEventSink;

impl EventSink for NoopEventSink {
    fn emit(&self, _payload: AgentEventPayload) {}
}
