//! Pure data protocol shared by the agent kernel, the session runtime and the UI.
//!
//! This crate is the single source of truth for every type that crosses the
//! `AgentCommand` (UI -> kernel) / `AgentEvent` (kernel -> UI) boundary, the
//! message model used inside the kernel, the provider-neutral LLM message
//! model and the tool declaration schema.
//!
//! It has **zero** dependency on the rest of the workspace (only `serde`),
//! so `ui-core` / `ui-pages` can depend on it without pulling in the kernel.

pub mod command;
pub mod event;
pub mod llm;
pub mod message;
pub mod snapshot;
pub mod tool;

pub use command::*;
pub use event::*;
pub use llm::*;
pub use message::*;
pub use snapshot::*;
pub use tool::*;

/// Current wire-protocol version. Bumped whenever a breaking change is made to
/// `AgentCommand` / `AgentEvent` / `SessionSnapshot` (JSON-RPC handshake and
/// external clients compare against this).
pub const PROTOCOL_VERSION: u32 = 1;
