//! `edit` default tool (design 6.1.3).

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::tools::{Tool, ToolContext, ToolInvocation, ToolResultPayload};

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// The built-in `edit` tool.
pub struct EditTool;

impl EditTool {
    /// Build the tool declaration.
    pub fn declaration() -> crate::agent_protocol::ToolDeclaration {
        let parameters = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Target file path. Leading `@` and `~` are handled." },
                "oldText": { "type": "string", "description": "Exact text to replace; must match uniquely." },
                "newText": { "type": "string", "description": "Replacement text; empty string deletes the matched segment." },
            },
            "required": ["path", "oldText", "newText"],
        });
        crate::agent_protocol::ToolDeclaration {
            name: "edit".to_string(),
            label: "Edit".to_string(),
            description: "对文件做唯一精确匹配替换：0 处或多于 1 处匹配都报错且不改文件；保留原文件换行风格、BOM、末尾换行状态与 Unix 权限位；同目录临时文件 + 原子 rename 落盘。".to_string(),
            prompt_snippet: Some("精确匹配替换文件中的一段文本".to_string()),
            prompt_guidelines: vec![
                "edit: oldText 必须从 read 结果中完整复制，包含足够上下文保证唯一匹配。".to_string(),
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
impl Tool for EditTool {
    fn declaration(&self) -> crate::agent_protocol::ToolDeclaration {
        Self::declaration()
    }

    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        let args = &invocation.arguments;
        let Some(path_arg) = args.get("path").and_then(Value::as_str) else {
            return ToolResultPayload::error("`path` 必须是字符串。", None);
        };
        let Some(old_text) = args.get("oldText").and_then(Value::as_str) else {
            return ToolResultPayload::error("`oldText` 必须是字符串。", None);
        };
        let Some(new_text) = args.get("newText").and_then(Value::as_str) else {
            return ToolResultPayload::error("`newText` 必须是字符串。", None);
        };

        let path = resolve_path(path_arg, &ctx.cwd, &ctx.bash.home);
        if !path.exists() {
            return ToolResultPayload::error(format!("文件不存在：{}", path.display()), None);
        }
        if path.is_dir() {
            return ToolResultPayload::error(format!("路径是目录：{}", path.display()), None);
        }

        let queue = ctx.file_queue.clone();
        let result = queue
            .with_lock(&path, || async { self.apply(&path, old_text, new_text) })
            .await;

        match result {
            Ok((details, text)) => ToolResultPayload::text(text, Some(details)),
            Err(e) => ToolResultPayload::error(e, None),
        }
    }
}

impl EditTool {
    fn apply(
        &self,
        path: &PathBuf,
        old_text: &str,
        new_text: &str,
    ) -> Result<(Value, String), String> {
        let raw = std::fs::read(path).map_err(|e| format!("读取失败：{e}"))?;

        let has_bom = raw.starts_with(UTF8_BOM);
        let body = if has_bom {
            &raw[UTF8_BOM.len()..]
        } else {
            &raw[..]
        };
        let content = String::from_utf8_lossy(body).into_owned();

        let is_crlf = content.contains("\r\n");
        let file_norm = content.replace("\r\n", "\n");
        let old_norm = old_text.replace("\r\n", "\n");
        let new_norm = new_text.replace("\r\n", "\n");

        if old_norm.is_empty() {
            return Err("`oldText` 不能为空；请先 read 查看最新内容。".to_string());
        }

        let occurrences = file_norm.match_indices(&old_norm).count();
        if occurrences == 0 {
            return Err("未找到匹配文本，请先用 read 查看最新内容。".to_string());
        }
        if occurrences > 1 {
            return Err(format!(
                "oldText 在文件中出现 {occurrences} 次，不唯一；请扩大上下文使匹配唯一，不做替换。"
            ));
        }

        let new_content_norm = file_norm.replacen(&old_norm, &new_norm, 1);

        let new_content = if is_crlf {
            new_content_norm.replace('\n', "\r\n")
        } else {
            new_content_norm
        };

        let mut out_bytes = Vec::with_capacity(new_content.len() + UTF8_BOM.len());
        if has_bom {
            out_bytes.extend_from_slice(UTF8_BOM);
        }
        out_bytes.extend_from_slice(new_content.as_bytes());

        // Preserve original permissions; new file would default to 0644.
        let perm = std::fs::metadata(path)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o644);

        let dir = path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join(format!(".tmp-{}", Uuid::new_v4()));

        std::fs::write(&tmp, &out_bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(perm));
        std::fs::rename(&tmp, path).map_err(|e| format!("原子替换失败：{e}"))?;

        let hunks = build_hunk(path, &file_norm, &old_norm, &new_norm);
        let added = new_norm.lines().count();
        let removed = old_norm.lines().count();
        let details = json!({
            "path": path.to_string_lossy().into_owned(),
            "hunks": [hunks],
            "added": added,
            "removed": removed,
        });

        let text = format!(
            "已替换 {} 处文本（+{} 行 / -{} 行）：{}",
            1,
            added,
            removed,
            path.display()
        );
        Ok((details, text))
    }
}

fn build_hunk(path: &Path, file: &str, old: &str, new: &str) -> Value {
    let start_line = file[..file.match_indices(old).next().map(|(i, _)| i).unwrap_or(0)]
        .matches('\n')
        .count()
        + 1;
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    let mut lines: Vec<Value> = Vec::new();
    for l in &old_lines {
        lines.push(json!({ "kind": "del", "text": l }));
    }
    for l in &new_lines {
        lines.push(json!({ "kind": "add", "text": l }));
    }

    json!({
        "path": path.to_string_lossy().into_owned(),
        "oldStart": start_line,
        "oldLines": old_lines.len(),
        "newStart": start_line,
        "newLines": new_lines.len(),
        "lines": lines,
    })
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
