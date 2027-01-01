//! Built-in extension trait (design 6.2.1).

use async_trait::async_trait;

use crate::api::ExtensionApi;
use crate::error::ExtensionResult;

/// A compile-time extension bundled with the agent host.
///
/// Extensions register tools, slash commands and lifecycle hooks during
/// [`init`](Self::init); they never hold mutable references to kernel state.
#[async_trait]
pub trait Extension: Send + Sync {
    /// Stable extension identifier (also the `source` field of its tools).
    fn name(&self) -> &str;

    /// Optional human description shown in the extension list.
    fn description(&self) -> Option<&str> {
        None
    }

    /// One-time initialization: register tools, commands and hooks on `api`.
    async fn init(&self, api: &mut ExtensionApi<'_>) -> ExtensionResult<()>;
}
