//! `init_all_arc` behaviour: the Arc-friendly host initialization entry binds
//! the host's weak registry view to a freshly allocated `Arc<ToolRegistry>`,
//! so `tool_search` and active-tool lookups keep upgrading at runtime.

mod common;

use std::sync::Arc;

use agent_core::tools::{Tool, ToolInvocation, ToolRegistry};
use agent_protocol::ToolExposure;
use extension_host::error::ExtensionError;
use extension_host::external::ExternalConfig;
use extension_host::tool_search::ToolSearchTool;
use extension_host::ExtensionHost;

use common::{register_stub, test_services, test_tool_context, MockShellRunner};

#[tokio::test]
async fn init_all_arc_rebinds_live_view_and_search_activates_deferred() {
    let mut registry = ToolRegistry::new();
    register_stub(
        &mut registry,
        "browser",
        ToolExposure::Deferred,
        "Open web pages in the built-in browser.",
    );
    register_stub(
        &mut registry,
        "terminal",
        ToolExposure::Deferred,
        "Drive the visible terminal.",
    );
    let registry = Arc::new(registry);

    let mut host = ExtensionHost::new(test_services(), registry.clone(), ExternalConfig::default());

    // The host holds only a downgraded weak view, so the input Arc is uniquely
    // held and can be unwrapped, re-registered, and re-allocated.
    let registry = host
        .init_all_arc(registry)
        .await
        .expect("init_all_arc should succeed");

    // The weak view is bound to the freshly allocated registry Arc: it upgrades
    // and sees the registered deferred tools.
    let view = host.search_view();
    let upgraded = view
        .upgrade_registry()
        .expect("weak registry view should upgrade");
    assert!(
        upgraded.declarations().iter().any(|d| d.name == "browser"),
        "live registry should expose browser"
    );
    drop(upgraded);

    // Direct activation through the host active set, resolved against the live
    // registry via the same weak view.
    host.active_tools().activate(&["browser".to_string()]).await;
    assert!(host.active_tools().is_active("browser"));

    // End-to-end through the meta-tool: execute `tool_search` against the host's
    // own view. The upgrade must succeed at runtime and the deferred terminal
    // tool must activate without a strong host reference to the registry.
    let tool = ToolSearchTool::new(view.clone());
    let inv = ToolInvocation {
        call_id: "1".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "terminal", "activate": true }),
    };
    let result = tool
        .execute(inv, &test_tool_context(Arc::new(MockShellRunner)))
        .await;
    let body = result.text_of();
    assert!(
        body.contains("terminal"),
        "keyword search should match terminal: {body}"
    );
    assert!(
        host.active_tools().is_active("terminal"),
        "activate=true should activate the deferred terminal tool"
    );

    // The returned registry Arc still carries the registered tools.
    assert!(registry.declarations().iter().any(|d| d.name == "terminal"));
}

#[tokio::test]
async fn init_all_arc_rejects_non_unique_registry_arc() {
    let registry = Arc::new(ToolRegistry::new());
    let _guard = registry.clone();

    let mut host = ExtensionHost::new(test_services(), registry.clone(), ExternalConfig::default());

    let err = host.init_all_arc(registry).await.unwrap_err();
    match err {
        ExtensionError::Other(msg) => assert!(
            msg.contains("uniquely held"),
            "unexpected error message: {msg}"
        ),
        other => panic!("expected Other(uniquely held), got {other:?}"),
    }
}
