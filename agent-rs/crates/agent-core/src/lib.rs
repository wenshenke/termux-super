//! Agent orchestration kernel: a faithful Rust port of Pi's `pi-agent-core`.
//!
//! Contents (design chapters 4 & 6):
//! - two-level loop with steering / follow-up queues (`agent_loop`)
//! - message model & tool scheduling with per-file mutation locks
//! - tool registry, `Tool` trait, `declare_tool_changes` incremental declarations
//! - the 4 default tools: `bash`, `read`, `edit`, `write`
//! - provider-agnostic `ModelClient` / `ModelResolver` traits (no HTTP here)
//!
//! Dependency rules (design 3.5): this crate must never depend on
//! `model-providers`, `extension-host`, any `ext-*`, `ui-*`, `session-store`
//! or Android/JNI crates.
//!
//! The public items exported from this file, `model`, `tools`, `context`,
//! `hooks`, `file_queue` and `agent_loop` form the frozen contract consumed by
//! the other workspace crates. The owning agent may add items, never break
//! these signatures.

pub mod accumulator;
pub mod agent_loop;
pub mod context;
pub mod convert;
pub mod declarations;
pub mod events;
pub mod file_queue;
pub mod hooks;
pub mod model;
pub mod prompt;
pub mod queue;
pub mod schema;
pub mod shell;
pub mod tools;

/// Re-exported so internal modules can refer to `crate::agent_protocol::...`.
pub use agent_protocol;

pub use agent_loop::{run_agent_loop, run_agent_loop_continue, AgentLoopOutcome};
pub use context::{
    default_active_tool_names, resolve_active_tools, AgentContext, AgentLoopConfig, AgentRunState,
};
pub use file_queue::FileMutationQueue;
pub use hooks::{
    AgentLoopHooks, BeforeToolCallDecision, EventSink, HookError, MessageQueues, NoopEventSink,
    NoopHooks, NoopQueues, TurnDecision,
};
pub use model::{
    ModelClient, ModelError, ModelErrorKind, ModelInfo, ModelRequest, ModelResolver, ModelStream,
    ProviderApi, ResolvedModel,
};
pub use prompt::{
    compose_system_prompt, compose_system_prompt_for_tools, default_prompt_parts,
    SystemPromptParts, DEFAULT_BASE_PROMPT,
};
pub use queue::{AgentQueues, QueueMode};
pub use schema::validate as validate_arguments;
pub use tools::{
    BashSettings, RegistryError, Tool, ToolContext, ToolInvocation, ToolRegistry, ToolUpdate,
    UpdateEmitter,
};

#[cfg(unix)]
pub use shell::LocalShellRunner;

pub use accumulator::OutputAccumulator;
pub use convert::{build_tools, convert_to_llm};
pub use declarations::declare_tool_changes;
pub use tools::core_tools;
