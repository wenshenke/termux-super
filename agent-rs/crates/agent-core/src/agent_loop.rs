//! The Pi-compatible two-level agent loop (design 4.3).
//!
//! Public entry points (frozen contract):
//! - [`run_agent_loop`]: start a new run with initial prompt message(s).
//! - [`run_agent_loop_continue`]: continue an existing context without adding
//!   a new prompt (retry after error / manual "continue").
//!
//! Behavioural requirements are covered by the U01-U17 test matrix (design
//! 13.1) which lives in `agent-core/tests/`.

use tokio_util::sync::CancellationToken;

use agent_protocol::{AgentMessage, StopReason};

use crate::context::{AgentContext, AgentLoopConfig};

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
/// 1. run the initial `declare_tool_changes` and prepend a runtime `System`
///    message carrying the initial `tools_added` declaration when needed;
/// 2. append prompts to `context.messages` and `new_messages`;
/// 3. emit `agent_start`, `turn_start`, and `message_start`/`message_end` for
///    each initial message;
/// 4. run the loop body (inner/outer loops, steering/follow-up queues,
///    streaming, tool execution, hooks, `agent_end`).
pub async fn run_agent_loop(
    _context: &mut AgentContext,
    _prompts: Vec<AgentMessage>,
    _config: &AgentLoopConfig,
    _cancel: CancellationToken,
) -> AgentLoopOutcome {
    // Implemented by the agent-core owner; see design 4.3.
    todo!("run_agent_loop is implemented in agent-core")
}

/// Continue a run from the existing context (design 4.3.1.2).
///
/// Entry validation: an empty context, or a context whose last message is an
/// `Assistant` message, is an immediate error (no message is appended).
pub async fn run_agent_loop_continue(
    _context: &mut AgentContext,
    _config: &AgentLoopConfig,
    _cancel: CancellationToken,
) -> AgentLoopOutcome {
    todo!("run_agent_loop_continue is implemented in agent-core")
}
