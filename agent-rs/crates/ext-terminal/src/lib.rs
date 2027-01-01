//! `ext-terminal` — built-in terminal extension.
//!
//! Registers the deferred `terminal` tool that drives the visible Termux
//! terminal screen through [`bridge_api::TerminalBridge`].
//!
//! # Frozen public API
//!
//! The crate root exports exactly one constructor, [`extension`], which the
//! runtime assembly layer calls with the host terminal bridge. The extension
//! identifier is [`EXTENSION_NAME`].

mod tool;

use std::sync::Arc;

use async_trait::async_trait;
use bridge_api::TerminalBridge;
use extension_host::{Extension, ExtensionApi, ExtensionError};

/// Stable identifier / tool source of this extension.
pub const EXTENSION_NAME: &str = "terminal";

/// Built-in extension exposing the deferred `terminal` tool.
pub struct TerminalExtension {
    terminal: Arc<dyn TerminalBridge>,
}

impl TerminalExtension {
    /// Create the extension on top of the host terminal bridge.
    pub fn new(terminal: Arc<dyn TerminalBridge>) -> Self {
        Self { terminal }
    }
}

#[async_trait]
impl Extension for TerminalExtension {
    fn name(&self) -> &str {
        EXTENSION_NAME
    }

    fn description(&self) -> Option<&str> {
        Some("Drive the visible Termux terminal session (list/new/send/keys/screen/close).")
    }

    async fn init(&self, api: &mut ExtensionApi<'_>) -> Result<(), ExtensionError> {
        let terminal = self.terminal.clone();
        api.register_tool(tool::declaration(), move |invocation, context| {
            let terminal = terminal.clone();
            async move { tool::execute(terminal, invocation, &context).await }
        })?;
        Ok(())
    }
}

/// Build the terminal extension for the given bridge.
pub fn extension(terminal: Arc<dyn TerminalBridge>) -> Arc<dyn Extension> {
    Arc::new(TerminalExtension::new(terminal))
}
