//! `FilesUiBridge`: visual linkage between the agent and the file manager
//! screen (screen 3) (design 9.4).

use async_trait::async_trait;

use crate::error::BridgeError;

/// Notify the file manager UI to navigate to / highlight paths.
#[async_trait]
pub trait FilesUiBridge: Send + Sync {
    /// Navigate screen 3 to `path` (enter it if it is a directory, otherwise
    /// enter its parent and select the file), add `selected_paths` to the
    /// selection, and when `focus` is true switch the app to screen 3. When
    /// `focus` is false only the background state is updated (a light notice
    /// is still emitted by the caller).
    async fn reveal(
        &self,
        path: &str,
        selected_paths: Vec<String>,
        focus: bool,
    ) -> Result<(), BridgeError>;
}
