//! `write` default tool (design 6.1.4).

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::tools::{Tool, ToolContext, ToolInvocation, ToolResultPayload};

/// The built-in `write` tool.
pub struct WriteTool;

impl WriteTool {
    /// Build the tool declaration.
    pub fn declaration() -> crate::agent_protocol::ToolDeclaration {
        let parameters = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Target file path. Leading `@` and `~` are handled." },
                "content": { "type": "string", "description": "Full file content. Empty string is allowed." },
            },
            "required": ["path", "content"],
        });
        crate::agent_protocol::ToolDeclaration {
            name: "write".to_string(),
            label: "Write".to_string(),
            description: "递归创建父目录并原子写入文件；覆盖时保留原文件权限，新文件默认 0644。"
                .to_string(),
            prompt_snippet: Some("新建或整体覆盖写入文件".to_string()),
            prompt_guidelines: vec![
                "write: 覆盖已有文件前确认内容完整；局部修改优先使用 edit。".to_string()
            ],
            parameters,
            exposure: crate::agent_protocol::ToolExposure::Core,
            default_active: true,
            execution_mode: crate::agent_protocol::ExecutionMode::Sequential,
            source: None,
        }
    }
}

#[async_trait]
impl Tool for WriteTool {
    fn declaration(&self) -> crate::agent_protocol::ToolDeclaration {
        Self::declaration()
    }

    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        let args = &invocation.arguments;
        let Some(path_arg) = args.get("path").and_then(Value::as_str) else {
            return ToolResultPayload::error("`path` 必须是字符串。", None);
        };
        let Some(content) = args.get("content").and_then(Value::as_str) else {
            return ToolResultPayload::error("`content` 必须是字符串。", None);
        };

        let path = resolve_path(path_arg, &ctx.cwd, &ctx.bash.home);
        let queue = ctx.file_queue.clone();
        let result = queue
            .with_lock(&path, || async { self.write_file(&path, content) })
            .await;

        match result {
            Ok((details, text)) => ToolResultPayload::text(text, Some(details)),
            Err(e) => ToolResultPayload::error(e, None),
        }
    }
}

impl WriteTool {
    fn write_file(&self, path: &PathBuf, content: &str) -> Result<(Value, String), String> {
        let created = !path.exists();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败：{e}"))?;
        }

        let perm = if created {
            0o644
        } else {
            std::fs::metadata(path)
                .map(|m| m.permissions().mode())
                .unwrap_or(0o644)
        };

        let dir = path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let tmp = dir.join(format!(".tmp-{}", Uuid::new_v4()));
        std::fs::write(&tmp, content.as_bytes()).map_err(|e| format!("写入临时文件失败：{e}"))?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(perm));
        std::fs::rename(&tmp, path).map_err(|e| format!("原子替换失败：{e}"))?;

        let bytes = content.len();
        let details = json!({
            "path": path.to_string_lossy().into_owned(),
            "bytes": bytes,
            "created": created,
        });
        let text = format!(
            "{} {}（{} 字节）",
            if created { "已创建" } else { "已覆盖" },
            path.display(),
            bytes
        );
        Ok((details, text))
    }
}

fn resolve_path(path: &str, cwd: &str, home: &Option<String>) -> PathBuf {
    let trimmed = path.strip_prefix('@').unwrap_or(path);
    let expanded = match trimmed.strip_prefix('~') {
        Some(rest) => {
            let home_dir = home
                .clone()
                .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/".into()));
            PathBuf::from(home_dir).join(rest.trim_start_matches('/'))
        }
        None => PathBuf::from(trimmed),
    };
    if expanded.is_absolute() {
        expanded
    } else {
        PathBuf::from(cwd).join(expanded)
    }
}
