//! `ext-files-ui` — built-in file-manager linkage extension.
//!
//! Registers the deferred `fm_show` tool that reveals a path in the visible
//! file-manager screen through [`bridge_api::FilesUiBridge`].
//!
//! # Frozen public API
//!
//! The crate root exports exactly one constructor, [`extension`], which the
//! runtime assembly layer calls with the host files-UI bridge. The extension
//! identifier is [`EXTENSION_NAME`].

mod tool;

use std::sync::Arc;

use async_trait::async_trait;
use bridge_api::FilesUiBridge;
use extension_host::{Extension, ExtensionApi, ExtensionError};

/// Stable identifier / tool source of this extension.
pub const EXTENSION_NAME: &str = "files-ui";

/// Built-in extension exposing the deferred `fm_show` tool.
pub struct FilesUiExtension {
    files_ui: Arc<dyn FilesUiBridge>,
}

impl FilesUiExtension {
    /// Create the extension on top of the host files-UI bridge.
    pub fn new(files_ui: Arc<dyn FilesUiBridge>) -> Self {
        Self { files_ui }
    }
}

#[async_trait]
impl Extension for FilesUiExtension {
    fn name(&self) -> &str {
        EXTENSION_NAME
    }

    fn description(&self) -> Option<&str> {
        Some("Reveal a file or directory in the visible file-manager screen.")
    }

    async fn init(&self, api: &mut ExtensionApi<'_>) -> Result<(), ExtensionError> {
        let files_ui = self.files_ui.clone();
        api.register_tool(tool::declaration(), move |invocation, context| {
            let files_ui = files_ui.clone();
            async move { tool::execute(files_ui, invocation, &context).await }
        })?;
        Ok(())
    }
}

/// Build the files-UI extension for the given bridge.
pub fn extension(files_ui: Arc<dyn FilesUiBridge>) -> Arc<dyn Extension> {
    Arc::new(FilesUiExtension::new(files_ui))
}
