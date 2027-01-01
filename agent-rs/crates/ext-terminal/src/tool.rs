//! The deferred `terminal` tool: declaration schema and bridge dispatch.

use std::sync::Arc;

use agent_core::tools::{ToolContext, ToolInvocation};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure, ToolResultPayload};
use bridge_api::{BridgeError, TerminalBridge};
use serde_json::{json, Value};

use super::EXTENSION_NAME;

/// Registered tool name.
pub const TOOL_NAME: &str = "terminal";

/// Default upper bound for the characters returned by `screen` (0 = bridge default).
const DEFAULT_MAX_CHARS: u32 = 16_000;

/// Build the tool declaration registered by this extension.
pub fn declaration() -> ToolDeclaration {
    let parameters = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["list", "new", "send", "keys", "screen", "close"],
                "description": "要执行的终端动作：list 列出全部会话；new 新建会话；send 向会话标准输入写入文本；keys 发送命名功能键；screen 读取当前屏幕内容；close 关闭会话。"
            },
            "session_id": {
                "type": "string",
                "description": "目标终端会话标识（除 list、new 外的动作必填，可由 list 返回获取）。"
            },
            "text": {
                "type": "string",
                "description": "send 动作要写入会话标准输入的原始 UTF-8 文本（如需回车换行，显式包含换行符）。"
            },
            "keys": {
                "type": "array",
                "items": { "type": "string" },
                "description": "keys 动作要依次发送的命名功能键序列，如 [\"ctrl+c\"]、[\"up\"]、[\"enter\"]、[\"esc\"]、[\"tab\"]、[\"down\"]、[\"left\"]、[\"right\"]、[\"home\"]、[\"end\"]、[\"pgup\"]、[\"pgdn\"]、[\"ctrl+d\"]、[\"ctrl+z\"]。"
            },
            "command": {
                "type": "string",
                "description": "new 动作可选：会话启动命令；缺省时启动登录 shell。"
            },
            "label": {
                "type": "string",
                "description": "new 动作可选：新建会话的标题。"
            },
            "scrollback_lines": {
                "type": "number",
                "minimum": 0,
                "description": "screen 动作附带读取的回滚历史行数，默认 0（只读当前屏幕）。"
            },
            "max_chars": {
                "type": "number",
                "minimum": 0,
                "description": "screen 动作返回文本的字符上限，默认 16000。"
            }
        },
        "required": ["action"],
        "additionalProperties": false
    });

    ToolDeclaration {
        name: TOOL_NAME.to_string(),
        label: "终端会话".to_string(),
        description: "操控第 2 屏可见的 Termux 终端会话：列出会话、新建 PTY、向交互程序写入文本或发送功能键、读取屏幕内容、关闭会话。普通一次性命令请优先使用 bash 工具。".to_string(),
        prompt_snippet: Some("terminal: 操控可见 Termux 终端（list/new/send/keys/screen/close）".to_string()),
        prompt_guidelines: vec![
            "terminal 用于需要查看或操控第 2 屏可见交互终端（如 vim、ssh、交互式 REPL）的场景；执行普通一次性命令请优先用 `bash` 工具。".to_string(),
            "terminal：用它启动需要长期在后台运行的服务或会话时，优先在终端内使用 `tmux`，方便用户切到第 2 屏围观。".to_string(),
            "terminal：向其发送交互输入后，等待片刻（可在下一次调用前用 bash sleep 或直接稍后）再调用 `screen` 读取最新屏幕，避免程序尚未刷新界面。".to_string(),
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
    terminal: Arc<dyn TerminalBridge>,
    invocation: ToolInvocation,
    _ctx: &ToolContext,
) -> ToolResultPayload {
    let args = invocation.arguments;
    let Some(action) = args.get("action").and_then(Value::as_str) else {
        return ToolResultPayload::error(
            "`action` 必须是字符串，可选值：list/new/send/keys/screen/close。",
            None,
        );
    };

    match action {
        "list" => list_sessions(&*terminal).await,
        "new" => create_session(&*terminal, &args).await,
        "send" => send_text(&*terminal, &args).await,
        "keys" => send_keys(&*terminal, &args).await,
        "screen" => read_screen(&*terminal, &args).await,
        "close" => close_session(&*terminal, &args).await,
        other => ToolResultPayload::error(
            format!("未知的 action `{other}`，可选值：list/new/send/keys/screen/close。"),
            None,
        ),
    }
}

async fn list_sessions(terminal: &dyn TerminalBridge) -> ToolResultPayload {
    match terminal.list_sessions().await {
        Ok(sessions) => {
            if sessions.is_empty() {
                return ToolResultPayload::text("当前没有活跃的终端会话。", Some(json!([])));
            }
            let mut lines = Vec::with_capacity(sessions.len());
            for s in &sessions {
                let pid = s.pid.map(|p| format!("，pid {p}")).unwrap_or_default();
                let foreground = if s.is_current_foreground {
                    "前台"
                } else {
                    "后台"
                };
                lines.push(format!(
                    "[{}] {} — {}（{}×{}，{foreground}{pid}）",
                    s.id, s.title, s.cwd_or_process, s.rows, s.cols
                ));
            }
            ToolResultPayload::text(
                format!("活跃终端会话：\n{}", lines.join("\n")),
                Some(json!(sessions)),
            )
        }
        Err(err) => bridge_error(&err),
    }
}

async fn create_session(terminal: &dyn TerminalBridge, args: &Value) -> ToolResultPayload {
    let command = opt_nonempty_str(args, "command");
    let label = opt_nonempty_str(args, "label");
    match terminal
        .create_session(command.as_deref(), label.as_deref())
        .await
    {
        Ok(created) => ToolResultPayload::text(
            format!(
                "已新建终端会话 `{}`（标题：{}）。",
                created.session_id, created.title
            ),
            Some(json!({
                "sessionId": created.session_id,
                "title": created.title
            })),
        ),
        Err(err) => bridge_error(&err),
    }
}

async fn send_text(terminal: &dyn TerminalBridge, args: &Value) -> ToolResultPayload {
    let Some(session_id) = required_str(args, "session_id") else {
        return missing_session();
    };
    let Some(text) = opt_nonempty_str(args, "text") else {
        return ToolResultPayload::error("`text` 必须是非空字符串。", None);
    };
    match terminal.send_text(&session_id, &text).await {
        Ok(bytes) => ToolResultPayload::text(
            format!("已向会话 `{session_id}` 写入 {bytes} 字节。"),
            Some(json!({ "sessionId": session_id, "bytesWritten": bytes })),
        ),
        Err(err) => bridge_error(&err),
    }
}

async fn send_keys(terminal: &dyn TerminalBridge, args: &Value) -> ToolResultPayload {
    let Some(session_id) = required_str(args, "session_id") else {
        return missing_session();
    };
    let Some(keys) = args.get("keys").and_then(Value::as_array) else {
        return ToolResultPayload::error(
            "`keys` 必须是字符串数组（如 [\"enter\"]、[\"ctrl+c\"]）。",
            None,
        );
    };
    if keys.is_empty() {
        return ToolResultPayload::error("`keys` 不能为空数组。", None);
    }
    let mut keys_out: Vec<String> = Vec::with_capacity(keys.len());
    for (idx, item) in keys.iter().enumerate() {
        let Some(k) = item.as_str() else {
            return ToolResultPayload::error(format!("`keys` 第 {idx} 项必须是非空字符串。"), None);
        };
        if k.is_empty() {
            return ToolResultPayload::error(format!("`keys` 第 {idx} 项必须是非空字符串。"), None);
        }
        keys_out.push(k.to_string());
    }
    match terminal.send_keys(&session_id, &keys_out).await {
        Ok(()) => ToolResultPayload::text(
            format!(
                "已向会话 `{session_id}` 发送 {} 个功能键：{:?}。",
                keys_out.len(),
                keys_out
            ),
            Some(json!({ "sessionId": session_id, "keys": keys_out })),
        ),
        Err(err) => bridge_error(&err),
    }
}

async fn read_screen(terminal: &dyn TerminalBridge, args: &Value) -> ToolResultPayload {
    let Some(session_id) = required_str(args, "session_id") else {
        return missing_session();
    };
    let scrollback = match u32_or(args, "scrollback_lines", 0) {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    let max_chars = match u32_or(args, "max_chars", DEFAULT_MAX_CHARS) {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    match terminal
        .read_screen(&session_id, scrollback, max_chars)
        .await
    {
        Ok(screen) => {
            let mut body = format!(
                "会话：{}（{}×{}，光标 {} 行 {} 列）",
                screen.title, screen.rows, screen.cols, screen.cursor_row, screen.cursor_col
            );
            if screen.truncated {
                body.push_str("\n（屏幕内容已被截断）");
            }
            body.push('\n');
            body.push_str(&screen.text);
            let details = json!({
                "sessionId": session_id,
                "title": screen.title,
                "rows": screen.rows,
                "cols": screen.cols,
                "cursorRow": screen.cursor_row,
                "cursorCol": screen.cursor_col,
                "truncated": screen.truncated
            });
            ToolResultPayload::text(body, Some(details))
        }
        Err(err) => bridge_error(&err),
    }
}

async fn close_session(terminal: &dyn TerminalBridge, args: &Value) -> ToolResultPayload {
    let Some(session_id) = required_str(args, "session_id") else {
        return missing_session();
    };
    match terminal.close_session(&session_id).await {
        Ok(()) => ToolResultPayload::text(
            format!("已关闭终端会话 `{session_id}`。"),
            Some(json!({ "sessionId": session_id })),
        ),
        Err(err) => bridge_error(&err),
    }
}

// ---- argument helpers -----------------------------------------------------

fn required_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn opt_nonempty_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn u32_or(args: &Value, key: &str, default: u32) -> Result<u32, ToolResultPayload> {
    match args.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or(0.0).max(0.0) as u32),
        Some(_) => Err(ToolResultPayload::error(
            format!("`{key}` 必须是非负数字。"),
            None,
        )),
    }
}

fn missing_session() -> ToolResultPayload {
    ToolResultPayload::error("缺少必填参数 `session_id`。", None)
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
