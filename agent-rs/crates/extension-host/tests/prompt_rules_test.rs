//! U12: prompt guidelines are injected only while the tool is active; they
//! disappear again when the tool is deactivated.

mod common;

use agent_core::prompt::compose_system_prompt;
use agent_core::prompt::SystemPromptParts;
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure};

fn browser_decl() -> ToolDeclaration {
    ToolDeclaration {
        name: "browser".to_string(),
        label: "Browser".to_string(),
        description: "Open web pages in the built-in browser.".to_string(),
        prompt_snippet: Some("browser: open pages in the built-in browser.".to_string()),
        prompt_guidelines: vec![
            "browser: open pages in the browser before falling back to bash curl.".to_string(),
        ],
        parameters: serde_json::json!({"type": "object"}),
        exposure: ToolExposure::Deferred,
        default_active: false,
        execution_mode: ExecutionMode::Parallel,
        source: Some("test".to_string()),
    }
}

#[test]
fn guidelines_absent_when_inactive_present_when_active() {
    let parts = SystemPromptParts::default();

    let inactive = compose_system_prompt(&parts, &[]);
    assert!(
        !inactive.contains("browser:"),
        "inactive tool must not inject guidelines"
    );

    let active = compose_system_prompt(&parts, &[browser_decl()]);
    assert!(
        active.contains("- browser: open pages"),
        "active guideline must appear"
    );

    let removed = compose_system_prompt(&parts, &[]);
    assert!(
        !removed.contains("browser:"),
        "deactivated tool guideline must disappear"
    );
}

#[test]
fn tool_search_guidelines_injected_when_active() {
    use agent_core::tools::Tool;
    use extension_host::{ActiveToolSet, ToolSearchView};
    use std::sync::Arc;

    let parts = SystemPromptParts::default();
    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let view = Arc::new(ToolSearchView {
        registry: std::sync::RwLock::new(std::sync::Weak::new()),
        active,
    });
    let tool = extension_host::tool_search::ToolSearchTool::new(view);
    let search_decl = tool.declaration();

    let inactive = compose_system_prompt(&parts, &[]);
    assert!(!inactive.contains("tool_search:"));

    let active = compose_system_prompt(&parts, &[search_decl]);
    assert!(
        active.contains("tool_search:"),
        "tool_search guideline must appear when active"
    );
}
