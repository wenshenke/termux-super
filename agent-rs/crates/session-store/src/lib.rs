//! # session-store
//!
//! Persistence for the Termux Agent: append-only JSONL session trees with
//! branching, non-destructive compaction, config files (`settings.json`,
//! `models.json`, `auth.json`), and skill / prompt / agent-file discovery.
//!
//! Layout mirrors design chapter 11; the session tree format follows design
//! 4.8; compaction invariants follow design 4.7.
//!
//! ## Modules
//!
//! - [`config`]: settings / models / auth load, atomic write, hot reload.
//! - [`session`]: JSONL session tree, context reconstruction, UI view, listing.
//! - [`compaction`]: token estimation and split-point planning.
//! - [`skills`]: SKILL.md registry, prompt templates, AGENTS.md discovery.
//! - [`paths`]: agent root layout and reversible safe-name encoding.
//!
//! ## Key conventions
//!
//! - **Append-only**: session files are appended to and flushed after every
//!   write; the original history is never rewritten (U14).
//! - **Corrupt tail tolerance**: a half-written last JSON line on disk is
//!   ignored and loading resumes at the last valid entry (U15).
//! - **Compaction summary**: when rebuilding context, the summarized ancestors
//!   are replaced by one synthesized [`AgentMessage::System`] message carrying
//!   the summary text (`[上下文压缩摘要]\n\n<summary>`); see
//!   [`session::SessionFile::build_context`].
//! - **File encoding**: session files live at
//!   `sessions/<encoded-cwd>/<yyyyMMdd-HHmmss>_<sessionId>.jsonl`; cwd is
//!   percent-encoded by [`paths::encode_dir_name`] (fully reversible).

pub mod compaction;
pub mod config;
pub mod error;
mod fs;
pub mod paths;
pub mod session;
pub mod skills;

pub use compaction::{
    create_compaction_entry_body, estimate_context_tokens, estimate_tokens, plan_compaction,
    CompactionPlan,
};
pub use config::{
    ApiProtocol, AuthStore, BrowserSettings, ConfigStore, ConsumptionMode, ExternalExtensionConfig,
    ModelInfo, ModelsConfig, Pricing, ProviderConfig, Settings,
};
pub use error::{StoreError, StoreResult};
pub use paths::{
    decode_dir_name, encode_dir_name, resolve_session_path, session_file_name, AgentPaths,
};
pub use session::{
    list_sessions, CompactionMarker, ContextView, Entry, EntryBody, SessionFile, SessionHeader,
    SessionState,
};

/// Re-export of the protocol types this crate builds on.
pub use agent_protocol;
