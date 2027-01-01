//! `ext-browser` — built-in browser extension.
//!
//! Registers the deferred `browser` tool that drives the isolated `:browser`
//! WebView process through [`bridge_api::BrowserBridge`].
//!
//! # Frozen public API
//!
//! The crate root exports exactly one constructor, [`extension`], which the
//! runtime assembly layer calls with the host browser bridge. The extension
//! identifier is [`EXTENSION_NAME`].

use std::sync::Arc;

use async_trait::async_trait;
use bridge_api::BrowserBridge;
use extension_host::{Extension, ExtensionApi, ExtensionError};

/// Stable identifier / tool source of this extension.
pub const EXTENSION_NAME: &str = "browser";

/// Built-in extension exposing the deferred `browser` tool.
pub struct BrowserExtension {
    #[allow(dead_code)]
    browser: Arc<dyn BrowserBridge>,
}

impl BrowserExtension {
    /// Create the extension on top of the host browser bridge.
    pub fn new(browser: Arc<dyn BrowserBridge>) -> Self {
        Self { browser }
    }
}

#[async_trait]
impl Extension for BrowserExtension {
    fn name(&self) -> &str {
        EXTENSION_NAME
    }

    fn description(&self) -> Option<&str> {
        Some("Drive the in-app browser (open/snapshot/screenshot/eval/act/tabs).")
    }

    async fn init(&self, _api: &mut ExtensionApi<'_>) -> Result<(), ExtensionError> {
        // Implementation owned by the ext-browser stream.
        Ok(())
    }
}

/// Build the browser extension for the given bridge.
pub fn extension(browser: Arc<dyn BrowserBridge>) -> Arc<dyn Extension> {
    Arc::new(BrowserExtension::new(browser))
}
