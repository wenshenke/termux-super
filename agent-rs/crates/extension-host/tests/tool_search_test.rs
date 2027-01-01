//! tool_search behaviour tests (U11): keyword / exact match, hidden isolation,
//! activate flag semantics.

mod common;

use std::sync::{Arc, RwLock};

use agent_core::tools::{Tool, ToolContext, ToolInvocation, ToolRegistry};
use agent_protocol::ToolExposure;
use extension_host::{ActiveToolSet, ToolSearchView};

use common::{register_stub, test_tool_context, MockShellRunner};

fn search_view(registry: &Arc<ToolRegistry>, active: &Arc<ActiveToolSet>) -> Arc<ToolSearchView> {
    Arc::new(ToolSearchView {
        registry: RwLock::new(Arc::downgrade(registry)),
        active: active.clone(),
    })
}

fn context() -> ToolContext {
    test_tool_context(Arc::new(MockShellRunner))
}

fn with_registry(build: impl FnOnce(&mut ToolRegistry)) -> Arc<ToolRegistry> {
    let mut registry = Arc::new(ToolRegistry::new());
    let guard = Arc::get_mut(&mut registry).expect("registry unique");
    build(guard);
    registry
}

#[tokio::test]
async fn exact_name_match_is_top_hit() {
    let registry = with_registry(|r| {
        register_stub(
            r,
            "browser",
            ToolExposure::Deferred,
            "Open web pages in the built-in browser.",
        );
        register_stub(
            r,
            "terminal",
            ToolExposure::Active,
            "Drive the visible terminal.",
        );
    });

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let tool = extension_host::tool_search::ToolSearchTool::new(search_view(&registry, &active));

    let inv = ToolInvocation {
        call_id: "1".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "browser", "activate": false }),
    };
    let result = tool.execute(inv, &context()).await;
    let body = result.text_of();
    assert!(
        body.contains("browser"),
        "exact match should appear: {body}"
    );
    assert!(
        !active.is_active("browser"),
        "activate=false must not activate"
    );
}

#[tokio::test]
async fn keyword_search_finds_deferred_tool_and_activates() {
    let registry = with_registry(|r| {
        register_stub(
            r,
            "browser",
            ToolExposure::Deferred,
            "Open web pages in the built-in browser.",
        );
        register_stub(
            r,
            "terminal",
            ToolExposure::Active,
            "Drive the visible terminal.",
        );
    });

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    active.seed(&registry).await;
    let tool = extension_host::tool_search::ToolSearchTool::new(search_view(&registry, &active));

    let inv = ToolInvocation {
        call_id: "2".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "web", "activate": true }),
    };
    let result = tool.execute(inv, &context()).await;
    let body = result.text_of();
    assert!(
        body.contains("browser"),
        "keyword 'web' should match browser: {body}"
    );
    assert!(
        active.is_active("browser"),
        "activate=true should activate the hit"
    );
}

#[tokio::test]
async fn hidden_tool_is_never_searchable() {
    let registry = with_registry(|r| {
        register_stub(
            r,
            "secret",
            ToolExposure::Hidden,
            "Internal-only capability.",
        );
        register_stub(r, "browser", ToolExposure::Deferred, "Open web pages.");
    });

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let tool = extension_host::tool_search::ToolSearchTool::new(search_view(&registry, &active));

    let inv = ToolInvocation {
        call_id: "3".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "secret", "activate": true }),
    };
    let result = tool.execute(inv, &context()).await;
    let body = result.text_of();
    assert!(
        !body.contains("secret"),
        "hidden tool must not appear: {body}"
    );
    assert!(!active.is_active("secret"));
}

#[tokio::test]
async fn unknown_query_returns_domain_hint() {
    let registry = with_registry(|r| {
        register_stub(r, "browser", ToolExposure::Deferred, "Open web pages.");
    });

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let tool = extension_host::tool_search::ToolSearchTool::new(search_view(&registry, &active));

    let inv = ToolInvocation {
        call_id: "4".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "zzz-no-such-tool" }),
    };
    let result = tool.execute(inv, &context()).await;
    let body = result.text_of();
    assert!(
        body.contains("browser"),
        "hint should list discoverable tools: {body}"
    );
}

#[tokio::test]
async fn activate_false_returns_schema_without_activation() {
    let registry = with_registry(|r| {
        register_stub(r, "browser", ToolExposure::Deferred, "Open web pages.");
    });

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let tool = extension_host::tool_search::ToolSearchTool::new(search_view(&registry, &active));

    let inv = ToolInvocation {
        call_id: "5".to_string(),
        name: "tool_search".to_string(),
        arguments: serde_json::json!({ "query": "browser", "activate": false }),
    };
    let result = tool.execute(inv, &context()).await;
    let body = result.text_of();
    assert!(
        body.contains("参数"),
        "view-only result should carry the schema"
    );
    assert!(!active.is_active("browser"));
}
