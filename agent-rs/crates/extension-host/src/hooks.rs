//! Extension lifecycle / middleware event hooks (design 6.2.2).
//!
//! Multiple extensions may subscribe to the same event; handlers run in
//! registration order as a chain.

use std::sync::{Arc, RwLock, Weak};

use agent_core::hooks::BeforeToolCallDecision;
use agent_core::tools::ToolInvocation;
use agent_protocol::AgentMessage;
use agent_protocol::ToolResultPayload;
use futures::future::BoxFuture;

use crate::active_tools::ActiveToolSet;
use crate::error::ExtensionResult;

/// Extension events the host can dispatch to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventName {
    /// Session created / resumed / switched: restore private state.
    SessionStart,
    /// Session closing: release per-session resources.
    SessionShutdown,
    /// Before each agent run starts: adjust base prompt / inject initial context.
    BeforeAgentStart,
    /// Non-destructive transform of the messages about to be sent to the model.
    Context,
    /// Before a tool executes: inspect / rewrite arguments, or cancel.
    BeforeToolCall,
    /// After a tool executed: rewrite content / details / is_error.
    AfterToolCall,
    /// Raw user text submitted: resolve slash commands / prompt templates.
    Input,
}

impl EventName {
    /// Wire name used by the external subprocess protocol (design 6.2.3).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SessionStart => "session_start",
            Self::SessionShutdown => "session_shutdown",
            Self::BeforeAgentStart => "before_agent_start",
            Self::Context => "context",
            Self::BeforeToolCall => "before_tool_call",
            Self::AfterToolCall => "after_tool_call",
            Self::Input => "input",
        }
    }

    /// Parse a wire name back into an [`EventName`].
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "session_start" => Some(Self::SessionStart),
            "session_shutdown" => Some(Self::SessionShutdown),
            "before_agent_start" => Some(Self::BeforeAgentStart),
            "context" => Some(Self::Context),
            "before_tool_call" => Some(Self::BeforeToolCall),
            "after_tool_call" | "tool_result" => Some(Self::AfterToolCall),
            "input" => Some(Self::Input),
            _ => None,
        }
    }
}

/// Outcome of resolving raw user input through the `input` hook chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputResolution {
    /// Command handled locally; do not submit anything to the model.
    HandledLocally,
    /// Submit the expanded prompt text instead of the raw input.
    Prompt(String),
    /// Leave the input unchanged.
    Unchanged,
}

/// Simple no-argument lifecycle hook.
pub type SyncHandler = Arc<dyn Fn() -> BoxFuture<'static, ExtensionResult> + Send + Sync>;

/// `context` hook: may only mutate the view sent to the model.
pub type ContextHandler = Arc<
    dyn Fn(
            &mut Vec<AgentMessage>,
            &agent_core::context::AgentContext,
        ) -> BoxFuture<'static, ExtensionResult>
        + Send
        + Sync,
>;

/// `before_tool_call` hook: may return a decision to proceed (with possibly
/// rewritten arguments) or cancel.
pub type BeforeToolCallHandler = Arc<
    dyn Fn(&ToolInvocation) -> BoxFuture<'static, Option<BeforeToolCallDecision>> + Send + Sync,
>;

/// `after_tool_call` hook: rewrites the result fed back to the model / UI.
pub type AfterToolCallHandler =
    Arc<dyn Fn(&ToolInvocation, &mut ToolResultPayload) -> BoxFuture<'static, ()> + Send + Sync>;

/// `input` hook: resolves slash commands / prompt templates.
pub type InputHandler = Arc<dyn Fn(&str) -> BoxFuture<'static, InputResolution> + Send + Sync>;

/// All hook registrations collected from one or more extensions.
#[derive(Default)]
pub struct HookRegistrations {
    pub session_start: Vec<SyncHandler>,
    pub session_shutdown: Vec<SyncHandler>,
    pub before_agent_start: Vec<SyncHandler>,
    pub context: Vec<ContextHandler>,
    pub before_tool_call: Vec<BeforeToolCallHandler>,
    pub after_tool_call: Vec<AfterToolCallHandler>,
    pub input: Vec<InputHandler>,
    pub finish_turn: Vec<SyncHandler>,
}

impl HookRegistrations {
    /// Append a handler to the chain for the given event.
    pub fn register(&mut self, event: EventName, handler: HookHandler) {
        match handler {
            HookHandler::Sync(h) => match event {
                EventName::SessionStart => self.session_start.push(h),
                EventName::SessionShutdown => self.session_shutdown.push(h),
                EventName::BeforeAgentStart => self.before_agent_start.push(h),
                _ => tracing::warn!(
                    event = event.as_str(),
                    "non-sync handler registered on a lifecycle event"
                ),
            },
            HookHandler::Context(h) => self.context.push(h),
            HookHandler::BeforeToolCall(h) => self.before_tool_call.push(h),
            HookHandler::AfterToolCall(h) => self.after_tool_call.push(h),
            HookHandler::Input(h) => self.input.push(h),
        }
    }
}

/// Enum erasure over the concrete handler types.
pub enum HookHandler {
    Sync(SyncHandler),
    Context(ContextHandler),
    BeforeToolCall(BeforeToolCallHandler),
    AfterToolCall(AfterToolCallHandler),
    Input(InputHandler),
}

/// Shared read view used by `tool_search` and active-tool queries.
///
/// The registry is held behind a `Weak` so the host does not keep a strong
/// registry reference; the weak slot is replaceable via [`rebind`] after the
/// caller allocates the registry `Arc`.
pub struct ToolSearchView {
    pub registry: RwLock<Weak<agent_core::tools::ToolRegistry>>,
    pub active: Arc<ActiveToolSet>,
}

impl ToolSearchView {
    /// Bind the weak registry view to a freshly allocated registry `Arc`.
    pub fn rebind(&self, registry: &Arc<agent_core::tools::ToolRegistry>) {
        *self.registry.write().unwrap() = Arc::downgrade(registry);
    }

    /// Upgrade the weak registry view, if the registry is still alive.
    pub fn upgrade_registry(&self) -> Option<Arc<agent_core::tools::ToolRegistry>> {
        self.registry.read().unwrap().upgrade()
    }
}
