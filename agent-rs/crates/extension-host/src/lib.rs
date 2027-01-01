//! Extension host: the Pi-compatible extension system for the Termux agent
//! (design 6.2).
//!
//! # Overview
//!
//! - [`Extension`] — a compile-time extension trait; extensions register tools,
//!   slash commands and lifecycle hooks through [`ExtensionApi`] during `init`.
//! - [`ExtensionHost`] — assembles built-in extensions, the shared
//!   [`ActiveToolSet`], slash commands and the external subprocess manager,
//!   and implements the kernel [`AgentLoopHooks`](agent_core::hooks::AgentLoopHooks)
//!   by dispatching events to registered handlers.
//! - [`tool_search`](tool_search::ToolSearchTool) — the meta-tool that searches
//!   the registry for deferred / optional tools and activates them.
//! - [`external`](external) — stdio JSON-RPC 2.0 manager for out-of-process
//!   extensions discovered under `<root>/<dir>/extension.json`.

pub mod active_tools;
pub mod api;
pub mod error;
pub mod extension;
pub mod external;
pub mod hooks;
pub mod host;
pub mod proxy;
pub mod services;
pub mod tool_search;

pub use active_tools::ActiveToolSet;
pub use api::{CommandHandler, CommandSpec, ExtensionApi, ToolHandler};
pub use error::{ExtensionError, ExtensionResult};
pub use extension::Extension;
pub use external::{ExternalConfig, ExternalExtensionManager, ExternalStatus, ExternalStatusInfo};
pub use hooks::{EventName, InputResolution, ToolSearchView};
pub use host::ExtensionHost;
pub use services::CommandAction;
