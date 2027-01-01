//! The `tool_search` meta-tool (design 6.1.5 / 6.3.2).

use std::sync::Arc;

use agent_core::tools::{Tool, ToolContext, ToolInvocation, ToolRegistry};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure, ToolResultPayload};
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::hooks::ToolSearchView;

/// Keyword scoring for one declaration against a query.
fn score(decl: &ToolDeclaration, query: &str) -> i32 {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return 0;
    }
    let name = decl.name.to_ascii_lowercase();
    if name == q {
        return 1000;
    }
    let mut score = 0;
    let label = decl.label.to_ascii_lowercase();
    let desc = decl.description.to_ascii_lowercase();
    let source = decl.source.clone().unwrap_or_default().to_ascii_lowercase();

    if name.contains(&q) {
        score += 200;
    }
    if label.contains(&q) {
        score += 150;
    }
    if desc.contains(&q) {
        score += 100;
    }
    if source.contains(&q) {
        score += 80;
    }

    let q_tokens: Vec<&str> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let name_tokens: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let label_tokens: Vec<&str> = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let desc_tokens: Vec<&str> = desc
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for token in q_tokens {
        if name_tokens.contains(&token) {
            score += 120;
        }
        if label_tokens.contains(&token) {
            score += 80;
        }
        if desc_tokens.contains(&token) {
            score += 40;
        }
        if source
            .split(|c: char| !c.is_alphanumeric())
            .any(|t| t == token)
        {
            score += 80;
        }
    }
    score
}

/// The meta-tool that searches the registry for deferred / optional tools and
/// activates them.
pub struct ToolSearchTool {
    view: Arc<ToolSearchView>,
}

impl ToolSearchTool {
    pub fn new(view: Arc<ToolSearchView>) -> Self {
        Self { view }
    }

    fn declaration() -> ToolDeclaration {
        ToolDeclaration {
            name: "tool_search".to_string(),
            label: "Tool search".to_string(),
            description:
                "Search the tool registry for deferred or optional tools (terminal, browser, \
                 file manager, third-party extensions) and activate the matches so they can be \
                 called in subsequent turns."
                    .to_string(),
            prompt_snippet: Some(
                "tool_search: search the registry for deferred tools by keyword and activate them."
                    .to_string(),
            ),
            prompt_guidelines: vec![
                "tool_search: when the current active tools lack a capability (browser, terminal, \
                 file manager, ...), call tool_search first to discover and activate the matching \
                 deferred tool; once activated, it is callable on the next turn."
                    .to_string(),
            ],
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "自然语言或关键词，例如 browser、网页、terminal、文件管理器。"
                    },
                    "limit": {
                        "type": "number",
                        "description": "最多返回几个匹配工具，默认 5。",
                        "default": 5,
                        "minimum": 1,
                        "maximum": 50
                    },
                    "activate": {
                        "type": "boolean",
                        "description": "true：激活命中的可激活工具；false：只查看完整参数说明，不激活。",
                        "default": true
                    }
                },
                "additionalProperties": false
            }),
            exposure: ToolExposure::Active,
            default_active: true,
            execution_mode: ExecutionMode::Parallel,
            source: None,
        }
    }
}

#[async_trait]
impl Tool for ToolSearchTool {
    fn declaration(&self) -> ToolDeclaration {
        Self::declaration()
    }

    async fn execute(&self, invocation: ToolInvocation, _ctx: &ToolContext) -> ToolResultPayload {
        let args = &invocation.arguments;
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let limit = args
            .get("limit")
            .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)))
            .map(|n| n.clamp(1.0, 50.0) as usize)
            .unwrap_or(5);
        let activate = args
            .get("activate")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let registry: Arc<ToolRegistry> = match self.view.registry.upgrade() {
            Some(registry) => registry,
            None => return ToolResultPayload::error("tool registry unavailable", None),
        };
        let mut hits: Vec<(i32, ToolDeclaration)> = registry
            .declarations()
            .into_iter()
            .filter(|d| d.is_discoverable())
            .map(|d| (score(&d, &query), d))
            .filter(|(s, _)| query.is_empty() || *s > 0)
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let hits: Vec<ToolDeclaration> = hits.into_iter().take(limit).map(|(_, d)| d).collect();

        if hits.is_empty() {
            let domains: Vec<String> = registry
                .declarations()
                .into_iter()
                .filter(|d| d.is_discoverable())
                .map(|d| format!("{}（{}）", d.name, d.label))
                .collect();
            let body = if domains.is_empty() {
                "No registered tool matches the query.".to_string()
            } else {
                format!(
                    "No tool matches. Available tool domains:\n- {}",
                    domains.join("\n- ")
                )
            };
            return ToolResultPayload::text(body, None);
        }

        if activate {
            let names: Vec<String> = hits
                .iter()
                .filter(|d| d.is_activatable())
                .map(|d| d.name.clone())
                .collect();
            if !names.is_empty() {
                self.view.active.activate(&names, &registry).await;
            }
            let mut lines = Vec::new();
            for d in &hits {
                lines.push(format!("- {}: {} — {}", d.name, d.label, d.description));
            }
            lines.push("工具完整参数定义将在下一请求自动下发。".to_string());
            ToolResultPayload::text(lines.join("\n"), None)
        } else {
            let mut lines = Vec::new();
            for d in &hits {
                lines.push(format!(
                    "- {} [{}]: {}\n  描述: {}\n  参数: {}",
                    d.name,
                    format!("{:?}", d.exposure).to_ascii_lowercase(),
                    d.label,
                    d.description,
                    serde_json::to_string_pretty(&d.parameters).unwrap_or_else(|_| "{}".into())
                ));
            }
            ToolResultPayload::text(lines.join("\n\n"), None)
        }
    }
}
