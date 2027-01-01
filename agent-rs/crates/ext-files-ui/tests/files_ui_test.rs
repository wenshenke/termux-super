//! ext-files-ui: deferred registration, bridge dispatch, validation and panic
//! isolation.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_core::tools::{ToolInvocation, ToolRegistry};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure};
use async_trait::async_trait;
use bridge_api::{BridgeError, FilesUiBridge};
use extension_host::error::ExtensionResult;
use extension_host::{Extension, ExtensionApi, ExtensionHost, ExternalConfig};
use serde_json::json;

use common::test_context;
use ext_files_ui::{extension, EXTENSION_NAME};

/// Mock [`FilesUiBridge`] recording reveal calls.
#[derive(Default)]
struct MockFilesUi {
    calls: std::sync::Mutex<Vec<(String, Vec<String>, bool)>>,
    fail: std::sync::Mutex<Option<BridgeError>>,
}

impl MockFilesUi {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn next_fail(&self, err: BridgeError) {
        *self.fail.lock().unwrap() = Some(err);
    }
}

#[async_trait]
impl FilesUiBridge for MockFilesUi {
    async fn reveal(
        &self,
        path: &str,
        selected: Vec<String>,
        focus: bool,
    ) -> Result<(), BridgeError> {
        self.calls
            .lock()
            .unwrap()
            .push((path.to_string(), selected.clone(), focus));
        if self.fail.lock().unwrap().take().is_some() {
            return Err(BridgeError::new("not_connected", "mock bridge unavailable"));
        }
        Ok(())
    }
}

fn default_config() -> ExternalConfig {
    ExternalConfig {
        root_dir: std::env::temp_dir().join(format!("ext-files-{}", std::process::id())),
        env: BTreeMap::new(),
        python_bin: None,
    }
}

async fn setup() -> (ToolRegistry, ExtensionHost, Arc<MockFilesUi>) {
    let mock = MockFilesUi::new();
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
    assert!(registry.contains("fm_show"));
    assert!(!host.active_tools().is_active("fm_show"));

    let decl = registry.get("fm_show").unwrap().declaration();
    assert_eq!(decl.exposure, ToolExposure::Deferred);
    assert!(!decl.default_active);
    assert_eq!(decl.source.as_deref(), Some(EXTENSION_NAME));
    assert_eq!(decl.execution_mode, ExecutionMode::Sequential);
    assert_eq!(decl.prompt_guidelines.len(), 2);
    for guideline in &decl.prompt_guidelines {
        assert!(
            guideline.starts_with("fm_show"),
            "guideline must start with the tool name: {guideline}"
        );
    }
}

#[tokio::test]
async fn tool_search_indexes_deferred_fm_show() {
    let (registry, host, _mock) = setup().await;
    let decl = registry.get("fm_show").unwrap().declaration();
    assert!(decl.is_discoverable());
    assert!(decl.is_activatable());
    assert!(!decl.is_active_by_default());
    assert_eq!(decl.name, "fm_show");
    assert!(!decl.label.is_empty());
    assert!(!decl.description.is_empty());
    assert!(!host.active_tools().is_active("fm_show"));
}

#[tokio::test]
async fn host_registers_tool_search_and_fm_show_is_activatable() {
    let (registry, host, _mock) = setup().await;

    assert!(
        registry.contains("tool_search"),
        "tool_search meta-tool must exist"
    );
    assert!(!host
        .active_tools()
        .active_names()
        .iter()
        .any(|n| n == "fm_show"));

    let decl = registry.get("fm_show").unwrap().declaration();
    assert!(decl.is_discoverable(), "fm_show must be searchable");
    assert!(decl.is_activatable(), "fm_show must be activatable");

    host.active_tools().activate(&["fm_show".to_string()]).await;
    assert!(host.active_tools().is_active("fm_show"));
}

#[tokio::test]
async fn reveal_false_keeps_background() {
    let (registry, _host, mock) = setup().await;
    let tool = registry.get("fm_show").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "fm_show".into(),
                arguments: json!({ "path": "/data/data/com.termux/files/home/report.pdf", "focus": false }),
            },
            &test_context(),
        )
        .await;
    assert!(!result.is_error, "reveal: {}", result.text_of());
    assert!(result.text_of().contains("后台"));
    let calls = mock.calls.lock().unwrap();
    let (path, selected, focus) = &calls[0];
    assert_eq!(path, "/data/data/com.termux/files/home/report.pdf");
    assert!(selected.is_empty());
    assert!(!focus);
}

#[tokio::test]
async fn reveal_true_switches_and_keeps_selection() {
    let (registry, _host, mock) = setup().await;
    let tool = registry.get("fm_show").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c1".into(),
                name: "fm_show".into(),
                arguments: json!({
                    "path": "/data/data/com.termux/files/home",
                    "focus": true,
                    "selected": ["a.pdf", "b.pdf"]
                }),
            },
            &test_context(),
        )
        .await;
    assert!(!result.is_error, "reveal: {}", result.text_of());
    assert!(result.text_of().contains("切换"));
    let calls = mock.calls.lock().unwrap();
    let (path, selected, focus) = &calls[0];
    assert_eq!(path, "/data/data/com.termux/files/home");
    assert_eq!(selected, &vec!["a.pdf".to_string(), "b.pdf".to_string()]);
    assert!(*focus);
}

#[tokio::test]
async fn invalid_arguments_return_clear_errors() {
    let (registry, _host, _mock) = setup().await;
    let tool = registry.get("fm_show").unwrap();

    let cases = vec![
        ("missing path", json!({})),
        ("empty path", json!({ "path": "  " })),
        (
            "selected not array",
            json!({ "path": "/tmp", "selected": "a.pdf" }),
        ),
        (
            "selected item non-string",
            json!({ "path": "/tmp", "selected": [1] }),
        ),
        (
            "selected item empty",
            json!({ "path": "/tmp", "selected": [""] }),
        ),
    ];

    for (label, arguments) in cases {
        let result = tool
            .execute(
                ToolInvocation {
                    call_id: "c".into(),
                    name: "fm_show".into(),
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
    }
}

#[tokio::test]
async fn bridge_error_is_surfaced_as_error_result() {
    let (registry, _host, mock) = setup().await;
    mock.next_fail(BridgeError::new("not_connected", "ui unavailable"));
    let tool = registry.get("fm_show").unwrap();
    let result = tool
        .execute(
            ToolInvocation {
                call_id: "c".into(),
                name: "fm_show".into(),
                arguments: json!({ "path": "/tmp" }),
            },
            &test_context(),
        )
        .await;
    assert!(result.is_error);
    assert!(result.text_of().contains("not_connected"));
    assert_eq!(result.details.expect("details")["code"], "not_connected");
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
