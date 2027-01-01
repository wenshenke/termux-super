//! ext-terminal: deferred registration, bridge dispatch, validation and
//! panic isolation (U18-style).

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_core::tools::{ToolInvocation, ToolRegistry};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure};
use async_trait::async_trait;
use bridge_api::{
    BridgeError, CreatedTerminalSession, ScreenReading, TerminalBridge, TerminalSessionInfo,
};
use extension_host::error::ExtensionResult;
use extension_host::{Extension, ExtensionApi, ExtensionHost, ExternalConfig};
use serde_json::json;

use common::test_context;
use ext_terminal::{extension, EXTENSION_NAME};

/// Mock [`TerminalBridge`] recording calls and returning canned data.
#[derive(Default)]
struct MockTerminal {
    sessions: std::sync::Mutex<Vec<TerminalSessionInfo>>,
    calls: std::sync::Mutex<Vec<String>>,
    fail: std::sync::Mutex<Option<BridgeError>>,
}

impl MockTerminal {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn seed_session(&self) {
        self.sessions.lock().unwrap().push(TerminalSessionInfo {
            id: "t1".to_string(),
            title: "shell".to_string(),
            cwd_or_process: "shell".to_string(),
            is_current_foreground: true,
            pid: Some(1234),
            rows: 24,
            cols: 80,
        });
    }

    fn record(&self, call: &str) {
        self.calls.lock().unwrap().push(call.to_string());
    }

    fn next_fail(&self, err: BridgeError) {
        *self.fail.lock().unwrap() = Some(err);
    }

    fn take_fail(&self) -> Result<(), BridgeError> {
        if self.fail.lock().unwrap().take().is_some() {
            return Err(BridgeError::new("not_connected", "mock bridge unavailable"));
        }
        Ok(())
    }
}

#[async_trait]
impl TerminalBridge for MockTerminal {
    async fn list_sessions(&self) -> Result<Vec<TerminalSessionInfo>, BridgeError> {
        self.record("list_sessions");
        self.take_fail()?;
        Ok(self.sessions.lock().unwrap().clone())
    }

    async fn create_session(
        &self,
        _command: Option<&str>,
        _label: Option<&str>,
    ) -> Result<CreatedTerminalSession, BridgeError> {
        self.record("create_session");
        self.take_fail()?;
        Ok(CreatedTerminalSession {
            session_id: "t1".to_string(),
            title: "shell".to_string(),
        })
    }

    async fn send_text(&self, _session_id: &str, _text: &str) -> Result<usize, BridgeError> {
        self.record("send_text");
        self.take_fail()?;
        Ok(12)
    }

    async fn send_keys(&self, _session_id: &str, _keys: &[String]) -> Result<(), BridgeError> {
        self.record("send_keys");
        self.take_fail()?;
        Ok(())
    }

    async fn read_screen(
        &self,
        _session_id: &str,
        _scrollback_lines: u32,
        _max_chars: u32,
    ) -> Result<ScreenReading, BridgeError> {
        self.record("read_screen");
        self.take_fail()?;
        Ok(ScreenReading {
            text: "hello terminal".to_string(),
            cursor_col: 2,
            cursor_row: 1,
            rows: 24,
            cols: 80,
            title: "shell".to_string(),
            truncated: false,
        })
    }

    async fn close_session(&self, _session_id: &str) -> Result<(), BridgeError> {
        self.record("close_session");
        self.take_fail()?;
        Ok(())
    }
}

fn default_config() -> ExternalConfig {
    ExternalConfig {
        root_dir: std::env::temp_dir().join(format!("ext-terminal-{}", std::process::id())),
        env: BTreeMap::new(),
        python_bin: None,
    }
}

/// Register the extension against a fresh host and registry, returning the
/// host and the unwrapped registry.
async fn setup(mock: Arc<MockTerminal>) -> (ExtensionHost, ToolRegistry) {
    let services = common::test_services();
    let registry = Arc::new(ToolRegistry::new());
    let mut host = ExtensionHost::new(services, registry.clone(), default_config());
    host.register_extension(extension(mock));
    let mut registry = Arc::try_unwrap(registry).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");
    (host, registry)
}

#[tokio::test]
async fn init_registers_deferred_tool_not_active() {
    let mock = MockTerminal::new();
    let (host, registry) = setup(mock).await;

    assert!(
        registry.contains("terminal"),
        "terminal tool must be registered"
    );
    assert!(
        !host.active_tools().is_active("terminal"),
        "deferred tool must start inactive"
    );

    let decl = registry.get("terminal").unwrap().declaration();
    assert_eq!(decl.exposure, ToolExposure::Deferred);
    assert!(!decl.default_active);
    assert_eq!(decl.source.as_deref(), Some(EXTENSION_NAME));
    assert_eq!(decl.execution_mode, ExecutionMode::Sequential);
    assert_eq!(decl.prompt_guidelines.len(), 3);
    for guideline in &decl.prompt_guidelines {
        assert!(
            guideline.starts_with("terminal"),
            "guideline must start with the tool name: {guideline}"
        );
    }
}

#[tokio::test]
async fn tool_search_indexes_deferred_terminal() {
    let mock = MockTerminal::new();
    let (host, registry) = setup(mock).await;

    let decl = registry.get("terminal").unwrap().declaration();
    assert!(decl.is_discoverable(), "deferred tool must be discoverable");
    assert!(decl.is_activatable(), "deferred tool must be activatable");
    assert!(!decl.is_active_by_default());
    assert_eq!(decl.name, "terminal");
    assert!(!decl.label.is_empty());
    assert!(!decl.description.is_empty());
    assert_eq!(decl.source.as_deref(), Some(EXTENSION_NAME));
    // The search engine scores by name / label / description / source, all of
    // which carry the terminal keyword so the tool surfaces on a terminal query.
    assert!(decl.name.to_ascii_lowercase().contains("terminal"));
    assert!(!host.active_tools().is_active("terminal"));

    host.active_tools()
        .activate(&["terminal".to_string()])
        .await;
    assert!(host.active_tools().is_active("terminal"));
}

#[tokio::test]
async fn host_registers_tool_search_and_terminal_is_activatable() {
    let mock = MockTerminal::new();
    let (host, registry) = setup(mock).await;

    // The meta tool is registered by the host; the deferred ext tool starts
    // inactive and is absent from the active declaration set.
    assert!(
        registry.contains("tool_search"),
        "tool_search meta-tool must exist"
    );
    assert!(!host
        .active_tools()
        .active_names()
        .iter()
        .any(|n| n == "terminal"));

    let decl = registry.get("terminal").unwrap().declaration();
    assert!(decl.is_discoverable(), "terminal must be searchable");
    assert!(decl.is_activatable(), "terminal must be activatable");

    // Activate through the shared active set (the tool_search meta tool drives
    // the same ActiveToolSet); afterwards the tool is active and callable.
    host.active_tools()
        .activate(&["terminal".to_string()])
        .await;
    assert!(host.active_tools().is_active("terminal"));
    assert!(host
        .active_tools()
        .active_names()
        .iter()
        .any(|n| n == "terminal"));
}

#[tokio::test]
async fn terminal_actions_dispatch_to_bridge() {
    let mock = MockTerminal::new();
    mock.seed_session();
    let (_host, registry) = setup(mock.clone()).await;

    let ctx = test_context();
    let tool = registry.get("terminal").unwrap();

    // list
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "list" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "list: {}", result.text_of());
    assert!(result.text_of().contains("t1"));

    // new
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c2".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "new", "command": "vim", "label": "editor" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "new: {}", result.text_of());
    assert!(result.text_of().contains("t1"));

    // send
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c3".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "send", "session_id": "t1", "text": "ls" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "send: {}", result.text_of());
    assert!(result.text_of().contains("12 字节"));

    // keys
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c4".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "keys", "session_id": "t1", "keys": ["enter", "ctrl+c"] }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "keys: {}", result.text_of());

    // screen
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c5".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "screen", "session_id": "t1", "scrollback_lines": 5, "max_chars": 1000 }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "screen: {}", result.text_of());
    assert!(result.text_of().contains("hello terminal"));

    // close
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c6".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "close", "session_id": "t1" }),
            },
            &ctx,
        )
        .await;
    assert!(!result.is_error, "close: {}", result.text_of());

    let calls = mock.calls.lock().unwrap();
    assert_eq!(
        *calls,
        vec![
            "list_sessions",
            "create_session",
            "send_text",
            "send_keys",
            "read_screen",
            "close_session"
        ]
    );
}

#[tokio::test]
async fn invalid_arguments_return_clear_errors() {
    let mock = MockTerminal::new();
    let (_host, registry) = setup(mock).await;

    let ctx = test_context();
    let tool = registry.get("terminal").unwrap();

    let cases = vec![
        ("no action", json!({})),
        ("unknown action", json!({ "action": "explode" })),
        (
            "send missing session",
            json!({ "action": "send", "text": "x" }),
        ),
        (
            "send missing text",
            json!({ "action": "send", "session_id": "t1" }),
        ),
        (
            "keys not array",
            json!({ "action": "keys", "session_id": "t1", "keys": "enter" }),
        ),
        (
            "keys empty",
            json!({ "action": "keys", "session_id": "t1", "keys": [] }),
        ),
        (
            "keys item non-string",
            json!({ "action": "keys", "session_id": "t1", "keys": [1] }),
        ),
        ("screen missing session", json!({ "action": "screen" })),
        ("close missing session", json!({ "action": "close" })),
    ];

    for (label, arguments) in cases {
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "c".into(),
                    name: "terminal".into(),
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
        assert!(
            !result.text_of().is_empty(),
            "{label} should carry a message"
        );
    }
}

#[tokio::test]
async fn bridge_error_is_surfaced_as_error_result() {
    let mock = MockTerminal::new();
    mock.next_fail(BridgeError::new("tab_not_found", "session missing"));
    let (_host, registry) = setup(mock).await;

    let tool = registry.get("terminal").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c".into(),
                name: "terminal".into(),
                arguments: json!({ "action": "list" }),
            },
            &test_context(),
        )
        .await;
    assert!(result.is_error);
    let body = result.text_of();
    assert!(body.contains("not_connected"));
    let details = result.details.expect("details present");
    assert_eq!(details["code"], "not_connected");
}

#[tokio::test]
async fn bridge_failures_surface_on_each_action() {
    let cases = vec![
        ("new", json!({ "action": "new" })),
        (
            "send",
            json!({ "action": "send", "session_id": "t1", "text": "ls" }),
        ),
        (
            "keys",
            json!({ "action": "keys", "session_id": "t1", "keys": ["enter"] }),
        ),
        ("screen", json!({ "action": "screen", "session_id": "t1" })),
        ("close", json!({ "action": "close", "session_id": "t1" })),
    ];

    for (label, arguments) in cases {
        let mock = MockTerminal::new();
        mock.next_fail(BridgeError::new("not_connected", "mock bridge unavailable"));
        let (_host, registry) = setup(mock).await;
        let tool = registry.get("terminal").unwrap();
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "c".into(),
                    name: "terminal".into(),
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
