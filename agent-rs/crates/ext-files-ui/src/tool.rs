//! The deferred `fm_show` tool: declaration schema and bridge dispatch.

use std::sync::Arc;

use agent_core::tools::{ToolContext, ToolInvocation};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure, ToolResultPayload};
use bridge_api::{BridgeError, FilesUiBridge};
use serde_json::{json, Value};

use super::EXTENSION_NAME;

/// Registered tool name.
pub const TOOL_NAME: &str = "fm_show";

/// Build the tool declaration registered by this extension.
pub fn declaration() -> ToolDeclaration {
    let parameters = json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "description": "要展示的文件或目录真实绝对路径。"
            },
            "focus": {
                "type": "boolean",
                "default": false,
                "description": "true：立即切换到文件管理器界面并高亮定位；false：仅在后台更新位置，不打断当前界面。"
            },
            "selected": {
                "type": "array",
                "items": { "type": "string" },
                "description": "同时多选高亮的其他文件路径列表（可选）。"
            }
        },
        "required": ["path"],
        "additionalProperties": false
    });

    ToolDeclaration {
        name: TOOL_NAME.to_string(),
        label: "文件管理器定位".to_string(),
        description: "在文件管理器界面中定位并高亮指定的文件或目录；文件本身的读写与处理仍由 read/write/edit/bash 完成。".to_string(),
        prompt_snippet: Some("fm_show: 在文件管理器界面定位展示文件或目录".to_string()),
        prompt_guidelines: vec![
            "fm_show：在用户的文件管理器界面中展示刚生成的文件、报告或下载结果；除非用户明确要求立即跳转查看，否则保持 focus=false 避免打断用户。".to_string(),
            "fm_show：文件的读写与处理请直接用 `read`/`write`/`edit`/`bash` 完成，`fm_show` 只负责界面定位。".to_string(),
        ],
        parameters,
        exposure: ToolExposure::Deferred,
        default_active: false,
        execution_mode: ExecutionMode::Sequential,
        source: Some(EXTENSION_NAME.to_string()),
    }
}

/// Tool entry point dispatched by the proxy tool.
pub async fn execute(
    files_ui: Arc<dyn FilesUiBridge>,
    invocation: ToolInvocation,
    _ctx: &ToolContext,
) -> ToolResultPayload {
    let args = invocation.arguments;
    let Some(path) = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ToolResultPayload::error("缺少必填参数 `path`（文件或目录的真实绝对路径）。", None);
    };

    let focus = args.get("focus").and_then(Value::as_bool).unwrap_or(false);

    let selected = match args.get("selected") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            let mut list: Vec<String> = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                let Some(item) = item.as_str() else {
                    return ToolResultPayload::error(
                        format!("`selected` 第 {idx} 项必须是字符串。"),
                        None,
                    );
                };
                if item.is_empty() {
                    return ToolResultPayload::error(
                        format!("`selected` 第 {idx} 项不能为空。"),
                        None,
                    );
                }
                list.push(item.to_string());
            }
            list
        }
        Some(_) => {
            return ToolResultPayload::error("`selected` 必须是字符串数组。", None);
        }
    };

    match files_ui.reveal(path, selected.clone(), focus).await {
        Ok(()) => {
            let mut body = if focus {
                format!("已切换到文件管理器并定位到：{path}。")
            } else {
                format!("已在后台定位到：{path}（未切换界面，可在文件管理器中查看）。")
            };
            if !selected.is_empty() {
                body.push_str(&format!(
                    "\n同时选中 {} 项：{}",
                    selected.len(),
                    selected.join("、")
                ));
            }
            let details = json!({
                "path": path,
                "focus": focus,
                "selected": selected
            });
            ToolResultPayload::text(body, Some(details))
        }
        Err(err) => bridge_error(&err),
    }
}

fn bridge_error(err: &BridgeError) -> ToolResultPayload {
    let text = match &err.hint {
        Some(hint) => format!("[{}] {}（提示：{}）", err.code, err.message, hint),
        None => format!("[{}] {}", err.code, err.message),
    };
    let details = json!({
        "code": err.code,
        "message": err.message,
        "hint": err.hint
    });
    ToolResultPayload::error(text, Some(details))
}
