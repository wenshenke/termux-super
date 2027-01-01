//! `agent-runtime`: the session boundary layer between the frozen kernel
//! (`agent-core`), the model providers, the session store, the extension host
//! and the host bridges.
//!
//! This crate owns the command dispatcher, the event bus, the session lifecycle,
//! context compaction, slash command resolution and the JSON-RPC Unix socket
//! server. Both the Android JNI shell and the headless CLI construct an
//! [`AgentRuntime`] through [`RuntimeOptions`].

pub mod bridge_stubs;
pub mod command_reply;
pub mod compaction;
pub mod error;
pub mod event_bus;
pub mod hooks;
pub mod models;
pub mod options;
pub mod provider_setup;
pub mod rpc;
pub mod runtime;
pub mod slash;

pub use command_reply::{CommandReply, ReplyError};
pub use error::RuntimeError;
pub use models::{registry_from_config, ModelsBackend};
pub use options::RuntimeOptions;
pub use provider_setup::ProviderSetup;
pub use runtime::{AgentRuntime, AgentSessionHandle};

pub use bridge_stubs::{
    UnsupportedBrowserBridge, UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
