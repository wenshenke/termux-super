//! The deferred `browser` tool: declaration schema and bridge dispatch.

use std::sync::Arc;

use agent_core::tools::{ToolContext, ToolInvocation};
use agent_protocol::{ExecutionMode, ToolDeclaration, ToolExposure, ToolResultPayload};
use bridge_api::{
    BridgeError, BrowserAction, BrowserBridge, BrowserOpenRequest, ScreenshotFormat, WaitUntil,
};
use serde_json::{json, Value};

use super::EXTENSION_NAME;

/// Registered tool name.
pub const TOOL_NAME: &str = "browser";

/// Default upper bound for DOM snapshot characters.
const DEFAULT_MAX_CHARS: u32 = 24_000;
/// Default eval timeout in milliseconds.
const DEFAULT_EVAL_TIMEOUT: u32 = 15_000;

/// Build the tool declaration registered by this extension.
pub fn declaration() -> ToolDeclaration {
    let action_schema = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["click", "fill", "press", "scroll", "wait", "navigate"],
                "description": "批量动作类型：click 点击；fill 填入文本；press 发送按键；scroll 滚动；wait 等待；navigate 跳转 URL。"
            },
            "ref": {
                "type": "string",
                "description": "snapshot 返回的元素引用编号（如 e12），与 selector、text 三选一。"
            },
            "selector": {
                "type": "string",
                "description": "CSS 选择器。"
            },
            "text": {
                "type": "string",
                "description": "按可见文本匹配元素。"
            },
            "value": {
                "type": "string",
                "description": "fill 动作要填入的值（受控组件由桥接层用原生 setter 派发 input/change 事件）。"
            },
            "key": {
                "type": "string",
                "description": "press 动作要发送的按键，如 Enter、Escape、Tab。"
            },
            "dy": {
                "type": "number",
                "description": "scroll 动作纵向滚动像素（向下为正）。"
            },
            "to": {
                "type": "string",
                "enum": ["top", "bottom"],
                "description": "scroll 动作滚动到页面顶部或底部。"
            },
            "ms": {
                "type": "number",
                "minimum": 0,
                "description": "wait 动作固定等待毫秒数。"
            },
            "url": {
                "type": "string",
                "description": "navigate 动作跳转的目标 URL。"
            }
        },
        "required": ["action"],
        "additionalProperties": false
    });

    let parameters = json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["open", "snapshot", "screenshot", "eval", "act", "tabs", "console", "shutdown", "back", "forward", "reload", "stop"],
                "description": "浏览器动作：open 打开/跳转 URL；snapshot 获取页面 DOM 快照；screenshot 截图；eval 执行 JS；act 执行批量交互动作；tabs 管理标签页；console 读取控制台日志；shutdown 关闭浏览器进程；back 网页后退；forward 网页前进；reload 重新加载；stop 停止当前加载。"
            },
            "url": { "type": "string", "description": "open / navigate 目标 URL。" },
            "newTab": { "type": "boolean", "default": false, "description": "open 是否新建标签页；默认 false，复用现有标签。" },
            "tabId": { "type": "string", "description": "目标标签 ID（open 返回值，或用 tabs list 获取）。" },
            "background": { "type": "boolean", "default": true, "description": "open 是否后台静默执行；默认 true 不拉起浏览器界面。需要用户查看时传 false。" },
            "waitUntil": {
                "type": "string",
                "enum": ["load", "domcontentloaded", "commit"],
                "default": "load",
                "description": "open 判定导航完成的阶段：load 加载完成；domcontentloaded DOM 解析完成；commit 提交首帧。"
            },
            "script": { "type": "string", "description": "eval 要在页面上下文执行的 JavaScript 代码。" },
            "timeoutMs": { "type": "number", "minimum": 0, "description": "open / eval 超时毫秒数；eval 默认 15000。" },
            "awaitPromise": { "type": "boolean", "default": true, "description": "eval 是否等待 Promise resolve；默认 true。" },
            "maxChars": { "type": "number", "minimum": 0, "description": "snapshot 返回 DOM 的字符上限，默认 24000。" },
            "includeScreenshot": { "type": "boolean", "default": false, "description": "snapshot 是否附带一张页面截图。" },
            "actions": {
                "type": "array",
                "items": action_schema,
                "description": "act 批量动作序列，按顺序执行，任一步失败立即停止。"
            },
            "timeoutMsPerStep": { "type": "number", "minimum": 0, "description": "act 单步超时毫秒数（可选）。" },
            "format": { "type": "string", "enum": ["jpeg", "png"], "default": "jpeg", "description": "screenshot 图片格式，默认 jpeg。" },
            "fullPage": { "type": "boolean", "default": false, "description": "screenshot 是否截取整页；默认 false 仅视口。" },
            "op": {
                "type": "string",
                "enum": ["list", "switch", "close"],
                "description": "tabs 子动作：list 列出标签；switch 切换到标签；close 关闭标签。"
            },
            "limit": { "type": "number", "minimum": 1, "maximum": 200, "description": "console 返回的日志条数上限，默认 20。" }
        },
        "required": ["action"],
        "additionalProperties": false
    });

    ToolDeclaration {
        name: TOOL_NAME.to_string(),
        label: "内置浏览器".to_string(),
        description: "操控内置 WebView 浏览器：打开页面、获取 DOM 快照、截图、执行 JavaScript、批量交互动作、网页历史后退/前进/刷新/停止、管理标签页与读取控制台日志。默认后台静默运行。".to_string(),
        prompt_snippet: Some("browser: 后台操控内置浏览器（open/snapshot/screenshot/eval/act/tabs/history）".to_string()),
        prompt_guidelines: vec![
            "browser 默认在后台静默运行，不会打断用户当前界面；需要用户查看时用 open 且 background=false。".to_string(),
            "browser：复杂页面数据优先用 `eval` 执行 JS 精确提取，交互点击优先先 `snapshot` 获取元素 ref，再用 `act` 批量完成多步动作减少来回。".to_string(),
            "browser：遇到验证码、滑块或人机验证时，不要尝试暴力绕过，把页面以 background=false 打开并告知用户手动完成后继续。".to_string(),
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
    browser: Arc<dyn BrowserBridge>,
    invocation: ToolInvocation,
    _ctx: &ToolContext,
) -> ToolResultPayload {
    let args = invocation.arguments;
    let Some(action) = args.get("action").and_then(Value::as_str) else {
        return ToolResultPayload::error(
            "`action` 必须是字符串，可选值：open/snapshot/screenshot/eval/act/tabs/console/shutdown/back/forward/reload/stop。",
            None,
        );
    };

    match action {
        "open" => open(&*browser, &args).await,
        "snapshot" => snapshot(&*browser, &args).await,
        "screenshot" => screenshot(&*browser, &args).await,
        "eval" => eval_js(&*browser, &args).await,
        "act" => act(&*browser, &args).await,
        "tabs" => tabs(&*browser, &args).await,
        "console" => console_logs(&*browser, &args).await,
        "shutdown" => shutdown(&*browser).await,
        "back" => history(&*browser, &args, HistoryAction::Back).await,
        "forward" => history(&*browser, &args, HistoryAction::Forward).await,
        "reload" => history(&*browser, &args, HistoryAction::Reload).await,
        "stop" => history(&*browser, &args, HistoryAction::Stop).await,
        other => ToolResultPayload::error(
            format!("未知的 action `{other}`，可选值：open/snapshot/screenshot/eval/act/tabs/console/shutdown/back/forward/reload/stop。"),
            None,
        ),
    }
}

async fn open(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(url) = opt_nonempty_str(args, "url") else {
        return ToolResultPayload::error("缺少必填参数 `url`。", None);
    };
    let timeout_ms = match u32_opt(args, "timeoutMs") {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    let request = BrowserOpenRequest {
        url: url.to_string(),
        new_tab: bool_or(args, "newTab", false),
        tab_id: opt_nonempty_str(args, "tabId"),
        background: bool_or(args, "background", true),
        wait_until: parse_wait_until(args.get("waitUntil").and_then(Value::as_str)),
        timeout_ms,
    };
    match browser.open(request).await {
        Ok(result) => ToolResultPayload::text(
            format!(
                "已打开页面：{}\n标签 ID：{}\nURL：{}",
                result.title, result.tab_id, result.url
            ),
            Some(json!({
                "tabId": result.tab_id,
                "url": result.url,
                "title": result.title
            })),
        ),
        Err(err) => bridge_error(&err),
    }
}

async fn snapshot(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let max_chars = match u32_or(args, "maxChars", DEFAULT_MAX_CHARS) {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    let include_screenshot = bool_or(args, "includeScreenshot", false);
    match browser
        .snapshot(&tab_id, max_chars, include_screenshot)
        .await
    {
        Ok(snap) => {
            let mut body = format!("标题：{}\nURL：{}\n", snap.title, snap.url);
            body.push_str(&snap.dom_outline);
            if let Some(path) = &snap.screenshot_path {
                body.push_str(&format!("\n截图：{path}"));
            }
            if snap.truncated {
                body.push_str(
                    "\n（页面内容过长已截断：可用 eval 精准提取局部 DOM，或滚动后再次 snapshot。）",
                );
            }
            let details = json!({
                "tabId": tab_id,
                "url": snap.url,
                "title": snap.title,
                "screenshotPath": snap.screenshot_path,
                "truncated": snap.truncated
            });
            ToolResultPayload::text(body, Some(details))
        }
        Err(err) => bridge_error(&err),
    }
}

async fn screenshot(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let format = parse_format(args.get("format").and_then(Value::as_str));
    let full_page = bool_or(args, "fullPage", false);
    match browser.screenshot(&tab_id, format, full_page).await {
        Ok(img) => ToolResultPayload::text(
            format!(
                "截图已保存：{}（{}×{}，{} 字节）",
                img.path, img.width, img.height, img.bytes
            ),
            Some(json!({
                "path": img.path,
                "width": img.width,
                "height": img.height,
                "bytes": img.bytes
            })),
        ),
        Err(err) => bridge_error(&err),
    }
}

async fn eval_js(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let Some(script) = opt_nonempty_str(args, "script") else {
        return ToolResultPayload::error("缺少必填参数 `script`。", None);
    };
    let timeout_ms = match u32_or(args, "timeoutMs", DEFAULT_EVAL_TIMEOUT) {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    let await_promise = bool_or(args, "awaitPromise", true);
    match browser
        .eval_js(&tab_id, &script, timeout_ms, await_promise)
        .await
    {
        Ok(result) => {
            let mut body = decode_json_result(&result.result_json);
            if result.truncated {
                if let Some(path) = &result.full_output_path {
                    body.push_str(&format!("\n（结果过长已截断，完整结果保存在：{path}。）"));
                } else {
                    body.push_str("\n（结果过长已截断。）");
                }
            }
            let details = json!({
                "tabId": tab_id,
                "truncated": result.truncated,
                "fullOutputPath": result.full_output_path
            });
            ToolResultPayload::text(body, Some(details))
        }
        Err(err) => bridge_error(&err),
    }
}

async fn act(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let Some(raw_actions) = args.get("actions").and_then(Value::as_array) else {
        return ToolResultPayload::error("`actions` 必须是非空的动作数组。", None);
    };
    if raw_actions.is_empty() {
        return ToolResultPayload::error("`actions` 不能为空数组。", None);
    }
    let mut actions: Vec<BrowserAction> = Vec::with_capacity(raw_actions.len());
    for (idx, item) in raw_actions.iter().enumerate() {
        match serde_json::from_value::<BrowserAction>(item.clone()) {
            Ok(action) => actions.push(action),
            Err(e) => {
                return ToolResultPayload::error(
                    format!("`actions` 第 {idx} 项解析失败：{e}。"),
                    None,
                )
            }
        }
    }
    let timeout_step = match u32_opt(args, "timeoutMsPerStep") {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    match browser.act(&tab_id, actions, timeout_step).await {
        Ok(result) => {
            let mut lines = Vec::new();
            for step in &result.results {
                let status = if step.success { "成功" } else { "失败" };
                let message = step
                    .message
                    .as_ref()
                    .map(|m| format!("：{m}"))
                    .unwrap_or_default();
                lines.push(format!(
                    "- [{}] {}：{status}{message}",
                    step.step_index + 1,
                    step.action
                ));
            }
            let mut body = format!(
                "已完成 {} 步动作。\n步骤结果：\n{}",
                result.completed_steps,
                lines.join("\n")
            );
            body.push_str(&format!(
                "\n当前页面：{} — {}",
                result.page_title, result.page_url
            ));
            let is_error = result.error_step.is_some();
            if let Some(step) = result.error_step {
                let message = result.error_message.as_deref().unwrap_or("未知错误");
                body.push_str(&format!("\n第 {step} 步失败：{message}"));
            }
            let details = json!({
                "tabId": tab_id,
                "completedSteps": result.completed_steps,
                "results": result.results,
                "pageUrl": result.page_url,
                "pageTitle": result.page_title,
                "errorStep": result.error_step,
                "errorMessage": result.error_message
            });
            ToolResultPayload {
                content: vec![agent_protocol::ToolResultContent::text(body)],
                details: Some(details),
                is_error,
                terminate: false,
            }
        }
        Err(err) => bridge_error(&err),
    }
}

async fn tabs(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let op = args.get("op").and_then(Value::as_str).unwrap_or("list");
    match op {
        "list" => match browser.tabs_list().await {
            Ok(tabs) => {
                if tabs.is_empty() {
                    return ToolResultPayload::text(
                        "当前没有打开的浏览器标签页。",
                        Some(json!([])),
                    );
                }
                let mut lines = Vec::with_capacity(tabs.len());
                for t in &tabs {
                    let active = if t.is_active { "前台" } else { "后台" };
                    let busy = if t.is_agent_busy { "，忙碌" } else { "" };
                    lines.push(format!(
                        "[{}] {} — {}（{active}{busy}）",
                        t.tab_id, t.title, t.url
                    ));
                }
                ToolResultPayload::text(
                    format!("浏览器标签页：\n{}", lines.join("\n")),
                    Some(json!(tabs)),
                )
            }
            Err(err) => bridge_error(&err),
        },
        "switch" => {
            let Some(tab_id) = required_str(args, "tabId") else {
                return missing_tab();
            };
            match browser.tabs_switch(&tab_id).await {
                Ok(tab) => ToolResultPayload::text(
                    format!("已切换到标签：{} — {}", tab.title, tab.url),
                    Some(json!(tab)),
                ),
                Err(err) => bridge_error(&err),
            }
        }
        "close" => {
            let Some(tab_id) = required_str(args, "tabId") else {
                return missing_tab();
            };
            match browser.tabs_close(&tab_id).await {
                Ok(()) => ToolResultPayload::text(
                    format!("已关闭标签页 `{tab_id}`。"),
                    Some(json!({ "tabId": tab_id })),
                ),
                Err(err) => bridge_error(&err),
            }
        }
        other => ToolResultPayload::error(
            format!("未知的 tabs op `{other}`，可选值：list/switch/close。"),
            None,
        ),
    }
}

async fn console_logs(browser: &dyn BrowserBridge, args: &Value) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let limit = match u32_or(args, "limit", 20) {
        Ok(v) => v,
        Err(payload) => return payload,
    };
    match browser.console_logs(&tab_id, limit).await {
        Ok(lines) => {
            if lines.is_empty() {
                ToolResultPayload::text(
                    "该标签暂无控制台日志。",
                    Some(json!({ "tabId": tab_id, "logs": [] })),
                )
            } else {
                ToolResultPayload::text(
                    format!(
                        "最近 {} 条控制台日志（新的在后）：\n{}",
                        lines.len(),
                        lines.join("\n")
                    ),
                    Some(json!({ "tabId": tab_id, "logs": lines })),
                )
            }
        }
        Err(err) => bridge_error(&err),
    }
}

async fn shutdown(browser: &dyn BrowserBridge) -> ToolResultPayload {
    match browser.shutdown().await {
        Ok(()) => ToolResultPayload::text("浏览器进程与全部 WebView 已关闭。", None),
        Err(err) => bridge_error(&err),
    }
}

/// History-navigation sub-action dispatched by the `back` / `forward` /
/// `reload` / `stop` top-level tool actions.
enum HistoryAction {
    Back,
    Forward,
    Reload,
    Stop,
}

async fn history(
    browser: &dyn BrowserBridge,
    args: &Value,
    action: HistoryAction,
) -> ToolResultPayload {
    let Some(tab_id) = required_str(args, "tabId") else {
        return missing_tab();
    };
    let result = match action {
        HistoryAction::Back => browser.go_back(&tab_id).await,
        HistoryAction::Forward => browser.go_forward(&tab_id).await,
        HistoryAction::Reload => browser.reload(&tab_id).await,
        HistoryAction::Stop => browser.stop_loading(&tab_id).await,
    };
    match result {
        Ok(hist) => {
            let label = match action {
                HistoryAction::Back => "网页后退",
                HistoryAction::Forward => "网页前进",
                HistoryAction::Reload => "重新加载页面",
                HistoryAction::Stop => "停止当前加载",
            };
            let body = format!("{label}完成。当前页面：{} — {}", hist.title, hist.url);
            let details = json!({
                "tabId": tab_id,
                "canGoBack": hist.can_go_back,
                "canGoForward": hist.can_go_forward,
                "url": hist.url,
                "title": hist.title,
            });
            ToolResultPayload::text(body, Some(details))
        }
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
    required_str(args, key)
}

fn bool_or(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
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

fn u32_opt(args: &Value, key: &str) -> Result<Option<u32>, ToolResultPayload> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Number(n)) => Ok(Some(n.as_f64().unwrap_or(0.0).max(0.0) as u32)),
        Some(_) => Err(ToolResultPayload::error(
            format!("`{key}` 必须是非负数字。"),
            None,
        )),
    }
}

fn parse_wait_until(v: Option<&str>) -> WaitUntil {
    match v {
        Some("domcontentloaded") | Some("domContentLoaded") => WaitUntil::DomContentLoaded,
        Some("commit") => WaitUntil::Commit,
        _ => WaitUntil::Load,
    }
}

fn parse_format(v: Option<&str>) -> ScreenshotFormat {
    match v {
        Some("png") => ScreenshotFormat::Png,
        _ => ScreenshotFormat::Jpeg,
    }
}

fn missing_tab() -> ToolResultPayload {
    ToolResultPayload::error(
        "缺少必填参数 `tabId`（可由 open 返回，或用 tabs list 获取）。",
        None,
    )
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

/// Turn the bridge's JSON-encoded eval result into a readable string.
fn decode_json_result(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::String(s)) => s,
        Ok(value) => serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw.to_string()),
        Err(_) => raw.to_string(),
    }
}
