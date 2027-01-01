//! Files-UI bridge: reveal a path on screen 3.

use async_trait::async_trait;
use bridge_api::error::BridgeError;
use bridge_api::files_ui::FilesUiBridge;

use crate::dispatch;
use crate::files_controller;
use crate::state;

/// JNI-backed [`FilesUiBridge`].
pub struct JniFilesUiBridge;

#[async_trait]
impl FilesUiBridge for JniFilesUiBridge {
    async fn reveal(
        &self,
        path: &str,
        _selected: Vec<String>,
        focus: bool,
    ) -> Result<(), BridgeError> {
        let state = state::lock();
        let Some(state) = state.as_ref() else {
            return Err(BridgeError::new("not_ready", "shell is not initialized"));
        };
        let abs = files_controller::resolve_path(path, &state.paths.home_dir.to_string_lossy());

        let state = state::lock();
        let Some(state) = state.as_ref() else {
            return Err(BridgeError::new("not_ready", "shell is not initialized"));
        };
        files_controller::navigate(state, 0, &abs);
        if focus {
            dispatch::request_page_switch(2);
        }
        Ok(())
    }
}
