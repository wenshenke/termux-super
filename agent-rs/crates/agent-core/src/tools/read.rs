//! `read` default tool (design 6.1.2).

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::Engine;
use serde_json::{json, Value};

use crate::tools::{Tool, ToolContext, ToolInvocation, ToolResultPayload};

/// Maximum characters per displayed line.
const MAX_LINE_CHARS: usize = 2000;
/// Default / maximum number of lines returned per call.
const DEFAULT_LIMIT: usize = 2000;
/// Longest image edge after downscaling for vision models.
const MAX_IMAGE_EDGE: u32 = 1568;

/// The built-in `read` tool.
pub struct ReadTool;

impl ReadTool {
    /// Build the tool declaration.
    pub fn declaration() -> crate::agent_protocol::ToolDeclaration {
        let parameters = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Absolute path, or relative to the session cwd. Leading `@` and `~` are handled." },
                "offset": { "type": "number", "minimum": 1, "description": "First line number (1-based). Default: 1." },
                "limit": { "type": "number", "minimum": 1, "maximum": DEFAULT_LIMIT as f64, "description": "Maximum lines. Default: 2000." },
            },
            "required": ["path"],
        });
        crate::agent_protocol::ToolDeclaration {
            name: "read".to_string(),
            label: "Read".to_string(),
            description: "读取文本文件（按行 offset/limit 分页）；自动识别 UTF-8/GBK 等编码并注明；图片文件在支持视觉的模型上缩放后以图片内容块返回，否则给出友好错误。".to_string(),
            prompt_snippet: Some("按行读取文件内容，支持 offset/limit 分页与图片识别".to_string()),
            prompt_guidelines: vec![
                "read: 大文件先用较小 limit 查看开头，再用 offset 继续向后读取。".to_string(),
            ],
            parameters,
            exposure: crate::agent_protocol::ToolExposure::Core,
            default_active: true,
            execution_mode: crate::agent_protocol::ExecutionMode::Parallel,
            source: None,
        }
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn declaration(&self) -> crate::agent_protocol::ToolDeclaration {
        Self::declaration()
    }

    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        let args = &invocation.arguments;
        let Some(path_arg) = args.get("path").and_then(Value::as_str) else {
            return ToolResultPayload::error("`path` 必须是字符串。", None);
        };

        let path = resolve_path(path_arg, &ctx.cwd, &ctx.bash.home);
        if !path.exists() {
            return ToolResultPayload::error(format!("文件不存在：{}", path.display()), None);
        }
        if path.is_dir() {
            return ToolResultPayload::error(
                format!("路径是目录，请使用 bash 列目录：{}", path.display()),
                None,
            );
        }

        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => return ToolResultPayload::error(format!("读取失败：{e}"), None),
        };

        if let Some(mime) = detect_image_mime(&bytes) {
            return self.read_image(&path, &bytes, mime, ctx).await;
        }

        let offset = args
            .get("offset")
            .and_then(Value::as_f64)
            .map(|v| v.max(1.0) as usize)
            .unwrap_or(1);
        let limit = args
            .get("limit")
            .and_then(Value::as_f64)
            .map(|v| v.clamp(1.0, DEFAULT_LIMIT as f64) as usize)
            .unwrap_or(DEFAULT_LIMIT);

        let (text, encoding) = decode_text(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();

        let start = offset.saturating_sub(1);
        let end = (start + limit).min(total);
        if start >= total {
            return ToolResultPayload::error(
                format!("offset={offset} 超出文件范围（共 {total} 行）。"),
                None,
            );
        }

        let mut out = String::new();
        out.push_str(&format!("path: {}\n", path.display()));
        out.push_str(&format!("encoding: {encoding}\n"));
        let mut line_truncated = false;
        for (idx, line) in lines[start..end].iter().enumerate() {
            let line_no = start + idx + 1;
            let display = if line.chars().count() > MAX_LINE_CHARS {
                line_truncated = true;
                let truncated: String = line.chars().take(MAX_LINE_CHARS).collect();
                format!("{truncated} …[行超长已截断]")
            } else {
                (*line).to_string()
            };
            out.push_str(&format!("{line_no}\t{display}\n"));
        }

        if total > end {
            out.push_str(&format!(
                "\n文件共 {total} 行，本次显示 {start}–{end} 行，可用 offset 继续读取。"
            ));
        }
        if line_truncated {
            out.push_str("\n部分单行超过 2000 字符已截断。");
        }

        let details = json!({
            "path": path.to_string_lossy().into_owned(),
            "totalLines": total,
            "offset": offset,
            "limit": limit,
            "encoding": encoding,
            "bytes": bytes.len(),
        });
        ToolResultPayload::text(out, Some(details))
    }
}

impl ReadTool {
    async fn read_image(
        &self,
        path: &Path,
        bytes: &[u8],
        mime: &str,
        ctx: &ToolContext,
    ) -> ToolResultPayload {
        if !ctx.supports_images {
            return ToolResultPayload::error(
                "当前模型不支持视觉输入，无法返回图片内容；请截图后用文本方式描述，或切换到多模态模型。",
                None,
            );
        }

        let img = match image::load_from_memory(bytes) {
            Ok(img) => img,
            Err(e) => return ToolResultPayload::error(format!("图片解码失败：{e}"), None),
        };
        let (w, h) = (img.width(), img.height());
        let resized = if w.max(h) > MAX_IMAGE_EDGE {
            img.resize(
                MAX_IMAGE_EDGE,
                MAX_IMAGE_EDGE,
                image::imageops::FilterType::Lanczos3,
            )
        } else {
            img
        };

        let mut cursor = std::io::Cursor::new(Vec::new());
        if let Err(e) = resized.write_to(&mut cursor, image::ImageFormat::Png) {
            return ToolResultPayload::error(format!("图片编码失败：{e}"), None);
        }
        let encoded = cursor.into_inner();
        let b64 = B64.encode(encoded);
        let text = format!(
            "图片：{}（原始 {}×{}，已缩放至 {}×{}，格式 {mime}）。",
            path.display(),
            w,
            h,
            resized.width(),
            resized.height()
        );

        ToolResultPayload {
            content: vec![
                crate::agent_protocol::ToolResultContent::Text { text },
                crate::agent_protocol::ToolResultContent::Image {
                    data_base64: Some(b64),
                    path: Some(path.to_string_lossy().into_owned()),
                    mime_type: "image/png".to_string(),
                },
            ],
            details: Some(json!({
                "path": path.to_string_lossy().into_owned(),
                "width": w,
                "height": h,
                "mime": mime,
            })),
            is_error: false,
            terminate: false,
        }
    }
}

fn decode_text(bytes: &[u8]) -> (String, &'static str) {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), "UTF-8");
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let encoding = detector.guess(None, true);
    let (cow, _, _) = encoding.decode(bytes);
    let name = encoding.name();
    (cow.into_owned(), normalize_encoding_name(name))
}

fn normalize_encoding_name(name: &str) -> &'static str {
    match name {
        "GB18030" | "GBK" | "GB2312" => "GBK/GB18030",
        "UTF-16LE" | "UTF-16BE" => "UTF-16",
        _ => "detected",
    }
}

fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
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
