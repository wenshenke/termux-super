//! U10 incremental declarations + U12 prompt guideline progressive disclosure.

mod common;

use agent_core::context::AgentContext;
use agent_core::core_tools;
use agent_core::declarations::declare_tool_changes;
use agent_core::prompt::compose_system_prompt;
use agent_core::tools::{Tool, ToolContext, ToolInvocation};
use agent_protocol::{ToolDeclaration, ToolExposure, ToolResultPayload};
use async_trait::async_trait;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;

/// A synthetic deferred tool used to exercise activation / removal.
struct StubTool {
    name: &'static str,
    guideline: &'static str,
}

#[async_trait]
impl Tool for StubTool {
    fn declaration(&self) -> ToolDeclaration {
        ToolDeclaration {
            name: self.name.into(),
            label: self.name.into(),
            description: format!("{} tool", self.name),
            prompt_snippet: Some(format!("{} snippet", self.name)),
            prompt_guidelines: vec![self.guideline.into()],
            parameters: json!({}),
            exposure: ToolExposure::Deferred,
            default_active: false,
            execution_mode: agent_protocol::ExecutionMode::Parallel,
            source: None,
        }
    }

    async fn execute(&self, _invocation: ToolInvocation, _ctx: &ToolContext) -> ToolResultPayload {
        ToolResultPayload::text("ok", None)
    }
}

fn decl_names(ctx: &AgentContext) -> Vec<String> {
    ctx.active_tool_names()
}

#[test]
fn u10_declare_add_once_no_repeat_then_remove() {
    let mut ctx = AgentContext::new(String::new(), core_tools());
    let seeded: HashSet<String> = ctx.active_tool_names().into_iter().collect();
    let mut declared = seeded.clone();
    let mut pending: Vec<agent_protocol::AgentMessage> = Vec::new();

    // Add the synthetic deferred tool.
    let stub = Arc::new(StubTool {
        name: "browser",
        guideline: "browser: open the visible tab",
    });
    ctx.tools.push(stub.clone());

    let added = declare_tool_changes(&ctx, &mut pending, &mut declared);
    assert!(added, "first activation produces a toolsAdded message");
    assert_eq!(pending.len(), 1);
    let sys = match pending.first() {
        Some(agent_protocol::AgentMessage::System { tools_added, .. }) => tools_added,
        other => panic!("expected system declaration, got {other:?}"),
    };
    assert_eq!(sys.len(), 1);
    assert_eq!(sys[0].name, "browser");

    // A second turn with no further change produces no declaration.
    pending.clear();
    let again = declare_tool_changes(&ctx, &mut pending, &mut declared);
    assert!(
        !again,
        "unchanged active set produces no repeated declaration"
    );
    assert!(pending.is_empty());

    // Remove the stub: a toolsRemoved declaration appears.
    ctx.tools.retain(|t| t.declaration().name != "browser");
    pending.clear();
    let removed = declare_tool_changes(&ctx, &mut pending, &mut declared);
    assert!(removed, "removal produces a toolsRemoved message");
    let sys = match pending.first() {
        Some(agent_protocol::AgentMessage::System { tools_removed, .. }) => tools_removed,
        other => panic!("expected system declaration, got {other:?}"),
    };
    assert_eq!(sys, &vec!["browser".to_string()]);
}

#[test]
fn u12_guidelines_only_appear_for_active_tools() {
    let parts = agent_core::prompt::default_prompt_parts(None, None);

    let active = [StubTool {
        name: "browser",
        guideline: "browser: open the visible tab",
    }];
    let active_decls: Vec<ToolDeclaration> = active.iter().map(|t| t.declaration()).collect();
    let active_prompt = compose_system_prompt(&parts, &active_decls);
    assert!(
        active_prompt.contains("browser: open the visible tab"),
        "active tool guideline is injected"
    );

    // Empty active set: no synthetic guideline leaks in.
    let empty_prompt = compose_system_prompt(&parts, &[]);
    assert!(!empty_prompt.contains("browser: open the visible tab"));

    // Sanity: the core tools names list matches expectations.
    assert!(
        decl_names(&AgentContext::new(String::new(), core_tools())).contains(&"bash".to_string())
    );
}
