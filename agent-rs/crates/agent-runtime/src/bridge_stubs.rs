//! Structured-error bridge stubs for headless / test hosts where the visible
//! terminal, browser and file-manager UI are not connected. Every method
//! returns a structured [`BridgeError`] rather than panicking.

use async_trait::async_trait;
use bridge_api::browser::{
    ActResult, BrowserAction, BrowserOpenRequest, BrowserOpenResult, BrowserTabInfo, EvalResult,
    ScreenshotFormat, ScreenshotResult, SnapshotResult,
};
use bridge_api::error::BridgeError;
use bridge_api::files_ui::FilesUiBridge;
use bridge_api::terminal::{
    CreatedTerminalSession, ScreenReading, TerminalBridge, TerminalSessionInfo,
};
use bridge_api::BrowserBridge;

fn unsupported(what: &str) -> BridgeError {
    BridgeError::unsupported(what)
}

/// Terminal bridge that reports the visible terminal is unavailable.
pub struct UnsupportedTerminalBridge;

#[async_trait]
impl TerminalBridge for UnsupportedTerminalBridge {
    async fn list_sessions(&self) -> Result<Vec<TerminalSessionInfo>, BridgeError> {
        Err(unsupported("terminal sessions"))
    }

    async fn create_session(
        &self,
        _command: Option<&str>,
        _label: Option<&str>,
    ) -> Result<CreatedTerminalSession, BridgeError> {
        Err(unsupported("terminal session creation"))
    }

    async fn send_text(&self, _session_id: &str, _text: &str) -> Result<usize, BridgeError> {
        Err(unsupported("terminal input"))
    }

    async fn send_keys(&self, _session_id: &str, _keys: &[String]) -> Result<(), BridgeError> {
        Err(unsupported("terminal key input"))
    }

    async fn read_screen(
        &self,
        _session_id: &str,
        _scrollback_lines: u32,
        _max_chars: u32,
    ) -> Result<ScreenReading, BridgeError> {
        Err(unsupported("terminal screen reading"))
    }

    async fn close_session(&self, _session_id: &str) -> Result<(), BridgeError> {
        Err(unsupported("terminal session close"))
    }
}

/// Browser bridge that reports the in-app browser is unavailable.
pub struct UnsupportedBrowserBridge;

#[async_trait]
impl BrowserBridge for UnsupportedBrowserBridge {
    async fn open(&self, _request: BrowserOpenRequest) -> Result<BrowserOpenResult, BridgeError> {
        Err(unsupported("browser open"))
    }

    async fn tabs_list(&self) -> Result<Vec<BrowserTabInfo>, BridgeError> {
        Err(unsupported("browser tabs"))
    }

    async fn tabs_switch(&self, _tab_id: &str) -> Result<BrowserTabInfo, BridgeError> {
        Err(unsupported("browser tab switch"))
    }

    async fn tabs_close(&self, _tab_id: &str) -> Result<(), BridgeError> {
        Err(unsupported("browser tab close"))
    }

    async fn eval_js(
        &self,
        _tab_id: &str,
        _script: &str,
        _timeout_ms: u32,
        _await_promise: bool,
    ) -> Result<EvalResult, BridgeError> {
        Err(unsupported("browser eval_js"))
    }

    async fn snapshot(
        &self,
        _tab_id: &str,
        _max_chars: u32,
        _include_screenshot: bool,
    ) -> Result<SnapshotResult, BridgeError> {
        Err(unsupported("browser snapshot"))
    }

    async fn act(
        &self,
        _tab_id: &str,
        _actions: Vec<BrowserAction>,
        _timeout_ms_per_step: Option<u32>,
    ) -> Result<ActResult, BridgeError> {
        Err(unsupported("browser act"))
    }

    async fn screenshot(
        &self,
        _tab_id: &str,
        _format: ScreenshotFormat,
        _full_page: bool,
    ) -> Result<ScreenshotResult, BridgeError> {
        Err(unsupported("browser screenshot"))
    }

    async fn console_logs(&self, _tab_id: &str, _limit: u32) -> Result<Vec<String>, BridgeError> {
        Err(unsupported("browser console logs"))
    }

    async fn shutdown(&self) -> Result<(), BridgeError> {
        Ok(())
    }
}

/// File-manager UI bridge that reports the visible file manager is unavailable.
pub struct UnsupportedFilesUiBridge;

#[async_trait]
impl FilesUiBridge for UnsupportedFilesUiBridge {
    async fn reveal(
        &self,
        _path: &str,
        _selected_paths: Vec<String>,
        _focus: bool,
    ) -> Result<(), BridgeError> {
        Err(unsupported("file manager reveal"))
    }
}
