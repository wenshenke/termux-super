//! `BrowserBridge`: drive the in-app WebView browser living in the `:browser`
//! process (design 9.3). Every large payload is returned as a file path, never
//! inline over Binder.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BridgeError;

/// When `open` should consider the navigation finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitUntil {
    #[default]
    Load,
    DomContentLoaded,
    Commit,
}

/// Request for opening / navigating a tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserOpenRequest {
    pub url: String,
    #[serde(default)]
    pub new_tab: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    /// `true` (default): work silently in the background, never launch the UI.
    #[serde(default = "default_true")]
    pub background: bool,
    #[serde(default)]
    pub wait_until: WaitUntil,
    /// Navigation wait timeout (default 30000 ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
}

fn default_true() -> bool {
    true
}

impl Default for BrowserOpenRequest {
    fn default() -> Self {
        Self {
            url: String::new(),
            new_tab: false,
            tab_id: None,
            background: true,
            wait_until: WaitUntil::Load,
            timeout_ms: None,
        }
    }
}

/// Result of `open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserOpenResult {
    pub tab_id: String,
    pub url: String,
    pub title: String,
}

/// Public information about a browser tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTabInfo {
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub is_active: bool,
    pub is_agent_busy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
}

/// Result of a history-navigation action (`go_back` / `go_forward` / `reload` /
/// `stop_loading`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserHistoryResult {
    /// Whether the WebView still has an entry to navigate back to.
    pub can_go_back: bool,
    /// Whether the WebView still has a forward entry to navigate to.
    pub can_go_forward: bool,
    /// Current page URL after the action.
    pub url: String,
    /// Current page title after the action.
    pub title: String,
}

/// Result of executing JS in a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalResult {
    /// JSON-encoded return value (JSON string literal when the result is a string).
    pub result_json: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_output_path: Option<String>,
}

/// Result of a compact DOM snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotResult {
    pub url: String,
    pub title: String,
    pub dom_outline: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    pub truncated: bool,
}

/// Where a scroll action goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScrollTarget {
    Top,
    Bottom,
}

/// Locator for an element inside the page (exactly one of the fields must be set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ElementLocator {
    /// Reference id from the latest `snapshot` (e.g. `"e12"`).
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub element_ref: Option<String>,
    /// CSS selector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Visible text match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One step of a batched `act` sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum BrowserAction {
    Click {
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        element_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Fill {
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        element_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        value: String,
    },
    Press {
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        element_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        key: String,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dy: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<ScrollTarget>,
    },
    Wait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
    },
    Navigate {
        url: String,
    },
}

/// Result of one `act` step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub step_index: usize,
    pub action: String,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Result of a batched `act` call. Execution stops at the first failing step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActResult {
    pub completed_steps: usize,
    pub results: Vec<StepResult>,
    pub page_url: String,
    pub page_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_step: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

/// Image format for screenshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScreenshotFormat {
    #[default]
    Jpeg,
    Png,
}

/// Metadata of a screenshot saved on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// Bridge to the WebView browser living in the `:browser` process.
#[async_trait]
pub trait BrowserBridge: Send + Sync {
    async fn open(&self, request: BrowserOpenRequest) -> Result<BrowserOpenResult, BridgeError>;

    async fn tabs_list(&self) -> Result<Vec<BrowserTabInfo>, BridgeError>;

    async fn tabs_switch(&self, tab_id: &str) -> Result<BrowserTabInfo, BridgeError>;

    async fn tabs_close(&self, tab_id: &str) -> Result<(), BridgeError>;

    /// Navigate the tab's web history back one entry.
    ///
    /// If there is no previous entry, implementations should report that via
    /// [`BrowserHistoryResult::can_go_back`] rather than failing.
    async fn go_back(&self, _tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        Err(BridgeError::unsupported("browser go_back"))
    }

    /// Navigate forward in the tab's web history.
    ///
    /// If there is no forward entry, implementations should report that via
    /// [`BrowserHistoryResult::can_go_forward`] rather than failing.
    async fn go_forward(&self, _tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        Err(BridgeError::unsupported("browser go_forward"))
    }

    /// Reload the current page in the tab.
    async fn reload(&self, _tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        Err(BridgeError::unsupported("browser reload"))
    }

    /// Stop any ongoing page load in the tab.
    async fn stop_loading(&self, _tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        Err(BridgeError::unsupported("browser stop_loading"))
    }

    /// Evaluate JS in a tab. Results larger than the transport limit are
    /// spilled to `full_output_path` and `truncated` is set.
    async fn eval_js(
        &self,
        tab_id: &str,
        script: &str,
        timeout_ms: u32,
        await_promise: bool,
    ) -> Result<EvalResult, BridgeError>;

    /// Compact DOM outline of the visible page (see design 9.3).
    async fn snapshot(
        &self,
        tab_id: &str,
        max_chars: u32,
        include_screenshot: bool,
    ) -> Result<SnapshotResult, BridgeError>;

    /// Run a batch of actions atomically in order, stopping at the first failure.
    async fn act(
        &self,
        tab_id: &str,
        actions: Vec<BrowserAction>,
        timeout_ms_per_step: Option<u32>,
    ) -> Result<ActResult, BridgeError>;

    /// Capture a screenshot to `$PREFIX/tmp/browser-shots/` and return its path.
    async fn screenshot(
        &self,
        tab_id: &str,
        format: ScreenshotFormat,
        full_page: bool,
    ) -> Result<ScreenshotResult, BridgeError>;

    /// Recent console / page-error lines buffered for the tab (newest last).
    async fn console_logs(&self, tab_id: &str, limit: u32) -> Result<Vec<String>, BridgeError>;

    /// Immediately destroy all WebViews and stop the `:browser` process.
    async fn shutdown(&self) -> Result<(), BridgeError>;
}
