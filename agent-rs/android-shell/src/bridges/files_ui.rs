//! Files-UI bridge: reveal a path on screen 3.

use async_trait::async_trait;
use bridge_api::error::BridgeError;
use bridge_api::files_ui::FilesUiBridge;

use crate::dispatch;
use crate::files_controller;
use crate::files_logic;
use crate::state;

/// JNI-backed [`FilesUiBridge`].
pub struct JniFilesUiBridge;

#[async_trait]
impl FilesUiBridge for JniFilesUiBridge {
    async fn reveal(
        &self,
        path: &str,
        selected_paths: Vec<String>,
        focus: bool,
    ) -> Result<(), BridgeError> {
        let state_guard = state::lock();
        let Some(state) = state_guard.as_ref() else {
            return Err(BridgeError::new("not_ready", "shell is not initialized"));
        };
        let home = state.paths.home_dir.to_string_lossy().into_owned();
        let abs = files_controller::resolve_path(path, &home);
        let (parent, highlight) = files_logic::reveal_target(&abs);
        drop(state_guard);

        let state_guard = state::lock();
        let Some(state) = state_guard.as_ref() else {
            return Err(BridgeError::new("not_ready", "shell is not initialized"));
        };
        // Load the parent directory before highlighting the target entry.
        files_controller::list_and_feed(state, 0, &parent);

        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        let segments = files_controller::breadcrumb(&parent);
        let mut selected = selected_paths;
        selected.extend(highlight);
        let actions = guard.files_reveal(segments, selected, focus);
        drop(guard);
        drop(state_guard);

        dispatch::dispatch(actions);
        Ok(())
    }
}
