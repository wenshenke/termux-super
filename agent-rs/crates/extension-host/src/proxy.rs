//! Wrapper turning an extension-registered handler into a kernel [`Tool`].

use async_trait::async_trait;
use futures::FutureExt;

use agent_core::tools::{Tool, ToolContext, ToolInvocation};
use agent_protocol::{ToolDeclaration, ToolResultPayload};

use crate::api::ToolHandler;

/// A tool registered by a built-in extension.
pub struct ProxyTool {
    declaration: ToolDeclaration,
    handler: ToolHandler,
}

impl ProxyTool {
    pub fn new(declaration: ToolDeclaration, handler: ToolHandler) -> Self {
        Self {
            declaration,
            handler,
        }
    }
}

#[async_trait]
impl Tool for ProxyTool {
    fn declaration(&self) -> ToolDeclaration {
        self.declaration.clone()
    }

    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        let fut = (self.handler)(invocation, ctx.clone());
        // Defensive: a panicking extension handler must never take the whole
        // agent loop down; surface it as an error tool result.
        match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
            Ok(payload) => payload,
            Err(_) => ToolResultPayload::error(
                format!("tool '{}' panicked during execution", self.declaration.name),
                None,
            ),
        }
    }
}
