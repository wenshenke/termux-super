//! ext-browser: deferred registration, bridge dispatch, truncation handling,
//! validation and panic isolation (U18).

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_core::tools::{ToolInvocation, ToolRegistry};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure};
use async_trait::async_trait;
use bridge_api::{
    ActResult, BridgeError, BrowserAction, BrowserBridge, BrowserHistoryResult, BrowserOpenRequest,
    BrowserOpenResult, BrowserTabInfo, EvalResult, ScreenshotFormat, ScreenshotResult,
    SnapshotResult, StepResult,
};
use extension_host::error::ExtensionResult;
use extension_host::{Extension, ExtensionApi, ExtensionHost, ExternalConfig};
use serde_json::json;

use common::test_context;
use ext_browser::{extension, EXTENSION_NAME};

/// Mock [`BrowserBridge`] recording calls and returning canned data.
#[derive(Default)]
struct MockBrowser {
    calls: std::sync::Mutex<Vec<String>>,
    fail: std::sync::Mutex<Option<BridgeError>>,
    truncated: std::sync::Mutex<bool>,
}

impl MockBrowser {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn record(&self, call: &str) {
        self.calls.lock().unwrap().push(call.to_string());
    }

    fn next_fail(&self, err: BridgeError) {
        *self.fail.lock().unwrap() = Some(err);
    }

    fn set_truncated(&self, value: bool) {
        *self.truncated.lock().unwrap() = value;
    }

    fn take_fail(&self) -> Result<(), BridgeError> {
        if self.fail.lock().unwrap().take().is_some() {
            return Err(BridgeError::new("not_connected", "mock bridge unavailable"));
        }
        Ok(())
    }
}

#[async_trait]
impl BrowserBridge for MockBrowser {
    async fn open(&self, request: BrowserOpenRequest) -> Result<BrowserOpenResult, BridgeError> {
        self.record("open");
        self.take_fail()?;
        Ok(BrowserOpenResult {
            tab_id: "b1".to_string(),
            url: request.url,
            title: "Example".to_string(),
        })
    }

    async fn tabs_list(&self) -> Result<Vec<BrowserTabInfo>, BridgeError> {
        self.record("tabs_list");
        self.take_fail()?;
        Ok(vec![BrowserTabInfo {
            tab_id: "b1".to_string(),
            url: "https://example.com".to_string(),
            title: "Example".to_string(),
            is_active: true,
            is_agent_busy: false,
            screenshot_path: None,
        }])
    }

    async fn tabs_switch(&self, tab_id: &str) -> Result<BrowserTabInfo, BridgeError> {
        self.record("tabs_switch");
        self.take_fail()?;
        Ok(BrowserTabInfo {
            tab_id: tab_id.to_string(),
            url: "https://example.com".to_string(),
            title: "Example".to_string(),
            is_active: true,
            is_agent_busy: false,
            screenshot_path: None,
        })
    }

    async fn tabs_close(&self, _tab_id: &str) -> Result<(), BridgeError> {
        self.record("tabs_close");
        self.take_fail()?;
        Ok(())
    }

    async fn go_back(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        self.record("go_back");
        self.take_fail()?;
        Ok(history_result(tab_id))
    }

    async fn go_forward(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        self.record("go_forward");
        self.take_fail()?;
        Ok(history_result(tab_id))
    }

    async fn reload(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        self.record("reload");
        self.take_fail()?;
        Ok(history_result(tab_id))
    }

    async fn stop_loading(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        self.record("stop_loading");
        self.take_fail()?;
        Ok(history_result(tab_id))
    }

    async fn eval_js(
        &self,
        _tab_id: &str,
        _script: &str,
        _timeout_ms: u32,
        _await_promise: bool,
    ) -> Result<EvalResult, BridgeError> {
        self.record("eval_js");
        self.take_fail()?;
        let truncated = *self.truncated.lock().unwrap();
        Ok(EvalResult {
            result_json: "\"hello\"".to_string(),
            truncated,
            full_output_path: if truncated {
                Some("/tmp/eval-full.json".to_string())
            } else {
                None
            },
        })
    }

    async fn snapshot(
        &self,
        _tab_id: &str,
        _max_chars: u32,
        _include_screenshot: bool,
    ) -> Result<SnapshotResult, BridgeError> {
        self.record("snapshot");
        self.take_fail()?;
        let truncated = *self.truncated.lock().unwrap();
        Ok(SnapshotResult {
            url: "https://example.com".to_string(),
            title: "Example".to_string(),
            dom_outline: "[e1] <a> 首页".to_string(),
            screenshot_path: None,
            truncated,
        })
    }

    async fn act(
        &self,
        _tab_id: &str,
        actions: Vec<BrowserAction>,
        _timeout_ms_per_step: Option<u32>,
    ) -> Result<ActResult, BridgeError> {
        self.record("act");
        self.take_fail()?;
        let results = actions
            .iter()
            .enumerate()
            .map(|(i, _action)| StepResult {
                step_index: i,
                action: format!("step{}", i + 1),
                success: true,
                message: None,
            })
            .collect();
        Ok(ActResult {
            completed_steps: actions.len(),
            results,
            page_url: "https://example.com".to_string(),
            page_title: "Example".to_string(),
            error_step: None,
            error_message: None,
        })
    }

    async fn screenshot(
        &self,
        _tab_id: &str,
        _format: ScreenshotFormat,
        _full_page: bool,
    ) -> Result<ScreenshotResult, BridgeError> {
        self.record("screenshot");
        self.take_fail()?;
        Ok(ScreenshotResult {
            path: "/tmp/shot.jpeg".to_string(),
            width: 800,
            height: 600,
            bytes: 12_345,
        })
    }

    async fn console_logs(&self, _tab_id: &str, _limit: u32) -> Result<Vec<String>, BridgeError> {
        self.record("console_logs");
        self.take_fail()?;
        Ok(vec!["line1".to_string(), "line2".to_string()])
    }

    async fn shutdown(&self) -> Result<(), BridgeError> {
        self.record("shutdown");
        self.take_fail()?;
        Ok(())
    }
}

fn history_result(_tab_id: &str) -> BrowserHistoryResult {
    BrowserHistoryResult {
        can_go_back: true,
        can_go_forward: false,
        url: "https://example.com".to_string(),
        title: "Example".to_string(),
    }
}

fn default_config() -> ExternalConfig {
    ExternalConfig {
        root_dir: std::env::temp_dir().join(format!("ext-browser-{}", std::process::id())),
        env: BTreeMap::new(),
        python_bin: None,
    }
}

async fn setup() -> (ToolRegistry, ExtensionHost, Arc<MockBrowser>) {
    let mock = MockBrowser::new();
    let services = common::test_services();
    let registry = Arc::new(ToolRegistry::new());
    let mut host = ExtensionHost::new(services, registry.clone(), default_config());
    host.register_extension(extension(mock.clone()));
    let mut registry = Arc::try_unwrap(registry).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");
    (registry, host, mock)
}

#[tokio::test]
async fn init_registers_deferred_tool_not_active() {
    let (registry, host, _mock) = setup().await;
    assert!(registry.contains("browser"));
    assert!(!host.active_tools().is_active("browser"));

    let decl = registry.get("browser").unwrap().declaration();
    assert_eq!(decl.exposure, ToolExposure::Deferred);
    assert!(!decl.default_active);
    assert_eq!(decl.source.as_deref(), Some(EXTENSION_NAME));
    assert_eq!(decl.execution_mode, ExecutionMode::Sequential);
    assert_eq!(decl.prompt_guidelines.len(), 3);
    for guideline in &decl.prompt_guidelines {
        assert!(
            guideline.starts_with("browser"),
            "guideline must start with the tool name: {guideline}"
        );
    }
}

#[tokio::test]
async fn tool_search_indexes_deferred_browser() {
    let (registry, host, _mock) = setup().await;
    let decl = registry.get("browser").unwrap().declaration();
    assert!(decl.is_discoverable());
    assert!(decl.is_activatable());
    assert!(!decl.is_active_by_default());
    assert_eq!(decl.name, "browser");
    assert!(!decl.label.is_empty());
    assert!(!decl.description.is_empty());
    assert!(!host.active_tools().is_active("browser"));

    host.active_tools().activate(&["browser".to_string()]).await;
    assert!(host.active_tools().is_active("browser"));
}

#[tokio::test]
async fn host_registers_tool_search_and_browser_is_activatable() {
    let (registry, host, _mock) = setup().await;

    assert!(
        registry.contains("tool_search"),
        "tool_search meta-tool must exist"
    );
    assert!(!host
        .active_tools()
        .active_names()
        .iter()
        .any(|n| n == "browser"));

    let decl = registry.get("browser").unwrap().declaration();
    assert!(decl.is_discoverable(), "browser must be searchable");
    assert!(decl.is_activatable(), "browser must be activatable");

    host.active_tools().activate(&["browser".to_string()]).await;
    assert!(host.active_tools().is_active("browser"));
}

#[tokio::test]
async fn browser_actions_dispatch_to_bridge() {
    let (registry, _host, mock) = setup().await;
    let ctx = test_context();
    let tool = registry.get("browser").unwrap();

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "browser".into(),
                arguments: json!({ "action": "open", "url": "https://example.com", "background": true }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "open: {}", result.text_of());
    assert!(result.text_of().contains("b1"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c2".into(),
                name: "browser".into(),
                arguments: json!({ "action": "snapshot", "tabId": "b1", "maxChars": 24000 }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "snapshot: {}", result.text_of());
    assert!(result.text_of().contains("首页"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c3".into(),
                name: "browser".into(),
                arguments: json!({ "action": "screenshot", "tabId": "b1", "format": "png", "fullPage": true }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "screenshot: {}", result.text_of());
    assert!(result.text_of().contains("/tmp/shot.jpeg"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c4".into(),
                name: "browser".into(),
                arguments: json!({ "action": "eval", "tabId": "b1", "script": "1+1", "awaitPromise": true }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "eval: {}", result.text_of());
    assert!(result.text_of().trim() == "hello");

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c5".into(),
                name: "browser".into(),
                arguments: json!({
                    "action": "act",
                    "tabId": "b1",
                    "actions": [
                        { "action": "click", "ref": "e1" },
                        { "action": "fill", "ref": "e2", "value": "x" }
                    ]
                }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "act: {}", result.text_of());
    assert!(result.text_of().contains("2 步"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c6".into(),
                name: "browser".into(),
                arguments: json!({ "action": "tabs", "op": "list" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "tabs list: {}", result.text_of());
    assert!(result.text_of().contains("b1"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c7".into(),
                name: "browser".into(),
                arguments: json!({ "action": "tabs", "op": "switch", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "tabs switch: {}", result.text_of());

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c8".into(),
                name: "browser".into(),
                arguments: json!({ "action": "tabs", "op": "close", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "tabs close: {}", result.text_of());

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c8b".into(),
                name: "browser".into(),
                arguments: json!({ "action": "back", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "back: {}", result.text_of());
    let details = result.details.expect("details");
    assert_eq!(details["canGoBack"], json!(true));
    assert_eq!(details["canGoForward"], json!(false));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c8c".into(),
                name: "browser".into(),
                arguments: json!({ "action": "forward", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "forward: {}", result.text_of());

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c8d".into(),
                name: "browser".into(),
                arguments: json!({ "action": "reload", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "reload: {}", result.text_of());

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c8e".into(),
                name: "browser".into(),
                arguments: json!({ "action": "stop", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "stop: {}", result.text_of());

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c9".into(),
                name: "browser".into(),
                arguments: json!({ "action": "console", "tabId": "b1", "limit": 20 }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "console: {}", result.text_of());
    assert!(result.text_of().contains("line2"));

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c10".into(),
                name: "browser".into(),
                arguments: json!({ "action": "shutdown" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "shutdown: {}", result.text_of());

    let calls = mock.calls.lock().unwrap();
    assert_eq!(
        *calls,
        vec![
            "open",
            "snapshot",
            "screenshot",
            "eval_js",
            "act",
            "tabs_list",
            "tabs_switch",
            "tabs_close",
            "go_back",
            "go_forward",
            "reload",
            "stop_loading",
            "console_logs",
            "shutdown"
        ]
    );
}

#[tokio::test]
async fn truncated_eval_and_snapshot_expose_full_output_path() {
    let (registry, _host, mock) = setup().await;
    mock.set_truncated(true);
    let ctx = test_context();
    let tool = registry.get("browser").unwrap();

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "e1".into(),
                name: "browser".into(),
                arguments: json!({ "action": "eval", "tabId": "b1", "script": "big()" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "eval: {}", result.text_of());
    assert!(result.text_of().contains("/tmp/eval-full.json"));
    let details = result.details.expect("details present");
    assert_eq!(details["truncated"], serde_json::json!(true));
    assert_eq!(
        details["fullOutputPath"],
        serde_json::json!("/tmp/eval-full.json")
    );

    let result = tool
        .execute(
            ToolInvocation {
                call_id: "e2".into(),
                name: "browser".into(),
                arguments: json!({ "action": "snapshot", "tabId": "b1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "snapshot: {}", result.text_of());
    assert!(result.text_of().contains("截断"));
    let details = result.details.expect("details present");
    assert_eq!(details["truncated"], serde_json::json!(true));
}

#[tokio::test]
async fn invalid_arguments_return_clear_errors() {
    let (registry, _host, _mock) = setup().await;
    let ctx = test_context();
    let tool = registry.get("browser").unwrap();

    let cases = vec![
        ("no action", json!({})),
        ("unknown action", json!({ "action": "explode" })),
        ("open missing url", json!({ "action": "open" })),
        (
            "eval missing tabId",
            json!({ "action": "eval", "script": "1" }),
        ),
        (
            "eval missing script",
            json!({ "action": "eval", "tabId": "b1" }),
        ),
        ("snapshot missing tabId", json!({ "action": "snapshot" })),
        (
            "screenshot missing tabId",
            json!({ "action": "screenshot" }),
        ),
        ("console missing tabId", json!({ "action": "console" })),
        (
            "act missing actions",
            json!({ "action": "act", "tabId": "b1" }),
        ),
        (
            "act empty actions",
            json!({ "action": "act", "tabId": "b1", "actions": [] }),
        ),
        (
            "act malformed action",
            json!({ "action": "act", "tabId": "b1", "actions": [{ "action": "navigate" }] }),
        ),
        (
            "tabs switch missing tabId",
            json!({ "action": "tabs", "op": "switch" }),
        ),
        (
            "tabs close missing tabId",
            json!({ "action": "tabs", "op": "close" }),
        ),
        (
            "tabs unknown op",
            json!({ "action": "tabs", "op": "explode" }),
        ),
        ("back missing tabId", json!({ "action": "back" })),
        ("forward missing tabId", json!({ "action": "forward" })),
        ("reload missing tabId", json!({ "action": "reload" })),
        ("stop missing tabId", json!({ "action": "stop" })),
    ];

    for (label, arguments) in cases {
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "c".into(),
                    name: "browser".into(),
                    arguments,
                },
                &ctx,
            )
            .await;
        assert!(
            result.is_error,
            "{label} should be an error: {}",
            result.text_of()
        );
    }
}

#[tokio::test]
async fn bridge_error_is_surfaced_as_error_result() {
    let (registry, _host, mock) = setup().await;
    mock.next_fail(BridgeError::new("tab_not_found", "tab missing"));
    let tool = registry.get("browser").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c".into(),
                name: "browser".into(),
                arguments: json!({ "action": "tabs", "op": "list" }),
            },
            &test_context(),
        )
        .await;
    assert!(result.is_error);
    assert!(result.text_of().contains("not_connected"));
    assert_eq!(result.details.expect("details")["code"], "not_connected");
}

#[tokio::test]
async fn history_actions_expose_history_state_and_schema() {
    let (registry, _host, mock) = setup().await;
    let ctx = test_context();
    let tool = registry.get("browser").unwrap();

    let pairs = [
        ("back", "go_back"),
        ("forward", "go_forward"),
        ("reload", "reload"),
        ("stop", "stop_loading"),
    ];
    for (action, _expected) in pairs {
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "h".into(),
                    name: "browser".into(),
                    arguments: json!({ "action": action, "tabId": "b1" }),
                },
                &ctx,
            )
            .await;
        assert!(!result.is_error, "{action}: {}", result.text_of());
        let details = result.details.expect("details");
        assert_eq!(details["tabId"], json!("b1"));
        assert!(details["canGoBack"].is_boolean());
        assert!(details["canGoForward"].is_boolean());
        assert_eq!(details["url"], json!("https://example.com"));
        assert_eq!(details["title"], json!("Example"));
    }

    let calls = mock.calls.lock().unwrap();
    assert_eq!(
        *calls,
        vec!["go_back", "go_forward", "reload", "stop_loading"]
    );

    let decl = registry.get("browser").unwrap().declaration();
    let enums = decl.parameters["properties"]["action"]["enum"]
        .as_array()
        .expect("action enum in schema");
    for action in ["back", "forward", "reload", "stop"] {
        assert!(
            enums.contains(&json!(action)),
            "schema must expose `{action}`"
        );
    }
}

#[tokio::test]
async fn bridge_failures_surface_on_each_action() {
    let cases = vec![
        (
            "open",
            json!({ "action": "open", "url": "https://example.com" }),
        ),
        ("snapshot", json!({ "action": "snapshot", "tabId": "b1" })),
        (
            "screenshot",
            json!({ "action": "screenshot", "tabId": "b1" }),
        ),
        (
            "eval",
            json!({ "action": "eval", "tabId": "b1", "script": "1" }),
        ),
        (
            "act",
            json!({ "action": "act", "tabId": "b1", "actions": [{ "action": "wait", "ms": 1 }] }),
        ),
        ("back", json!({ "action": "back", "tabId": "b1" })),
        ("forward", json!({ "action": "forward", "tabId": "b1" })),
        ("reload", json!({ "action": "reload", "tabId": "b1" })),
        ("stop", json!({ "action": "stop", "tabId": "b1" })),
        ("console", json!({ "action": "console", "tabId": "b1" })),
        ("shutdown", json!({ "action": "shutdown" })),
    ];

    for (label, arguments) in cases {
        let (registry, _host, mock) = setup().await;
        mock.next_fail(BridgeError::new("not_connected", "mock bridge unavailable"));
        let tool = registry.get("browser").unwrap();
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "c".into(),
                    name: "browser".into(),
                    arguments,
                },
                &test_context(),
            )
            .await;
        assert!(
            result.is_error,
            "{label} should be an error: {}",
            result.text_of()
        );
        assert!(result.text_of().contains("not_connected"), "{label}");
        assert_eq!(
            result.details.expect("details")["code"],
            "not_connected",
            "{label}"
        );
    }
}

/// An extension whose tool handler panics; the host must turn it into an
/// error result instead of taking the process down.
struct PanicExtension;

#[async_trait]
impl Extension for PanicExtension {
    fn name(&self) -> &str {
        "panic-ext"
    }

    async fn init(&self, api: &mut ExtensionApi<'_>) -> ExtensionResult<()> {
        api.register_tool(
            ToolDeclaration {
                name: "panic_tool".to_string(),
                label: "Panic".to_string(),
                description: "deliberately panics".to_string(),
                prompt_snippet: None,
                prompt_guidelines: Vec::new(),
                parameters: json!({ "type": "object" }),
                exposure: ToolExposure::Active,
                default_active: true,
                execution_mode: ExecutionMode::Parallel,
                source: None,
            },
            |_inv, _ctx| async {
                panic!("boom");
            },
        )?;
        Ok(())
    }
}

#[tokio::test]
async fn panicking_handler_is_captured_as_error() {
    let services = common::test_services();
    let registry = Arc::new(ToolRegistry::new());
    let mut host = ExtensionHost::new(services, registry.clone(), default_config());
    host.register_extension(Arc::new(PanicExtension));
    let mut registry = Arc::try_unwrap(registry).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");

    let tool = registry.get("panic_tool").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "p".into(),
                name: "panic_tool".into(),
                arguments: json!({}),
            },
            &test_context(),
        )
        .await;
    assert!(result.is_error, "panic must become an error result");
    assert!(result.text_of().contains("panic"));
}
