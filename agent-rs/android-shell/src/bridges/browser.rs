//! Browser bridge over the static `BrowserBridgeClient.call` facade.

use async_trait::async_trait;
use bridge_api::browser::{
    ActResult, BrowserAction, BrowserBridge, BrowserHistoryResult, BrowserOpenRequest,
    BrowserOpenResult, BrowserTabInfo, EvalResult, ScreenshotFormat, ScreenshotResult,
    SnapshotResult, StepResult,
};
use bridge_api::error::BridgeError;
use jni::objects::JValueOwned;
use serde_json::{json, Value};

use crate::native_bridge;

const BROWSER_CLASS: &str = "com/termux/app/browser/BrowserBridgeClient";

/// JNI-backed [`BrowserBridge`].
pub struct JniBrowserBridge;

fn bridge_err(code: &str, message: impl Into<String>) -> BridgeError {
    BridgeError::new(code, message)
}

fn jni_string<'local>(env: &mut jni::JNIEnv<'local>, text: &str) -> Option<JValueOwned<'local>> {
    native_bridge::owned_string(env, text)
}

/// Call the Java facade and unwrap the common `{ok, data, error}` envelope.
fn call(method: &str, args: Value) -> Result<Value, BridgeError> {
    let args_json = serde_json::to_string(&args).unwrap_or_else(|_| "{}".to_owned());
    let raw = native_bridge::with_attached(move |env| {
        let method_arg = jni_string(env, method)?;
        let args_arg = jni_string(env, &args_json)?;
        native_bridge::call_static_string(
            env,
            BROWSER_CLASS,
            "call",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[method_arg, args_arg],
        )
    })
    .flatten()
    .ok_or_else(|| bridge_err("jni", "browser call failed"))?;

    let envelope: Value = serde_json::from_str(raw.as_str())
        .map_err(|e| bridge_err("decode", format!("browser envelope: {e}")))?;
    let ok = envelope
        .get("ok")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !ok {
        let error = envelope.get("error");
        let code = error
            .and_then(|e| e.get("code"))
            .and_then(|v| v.as_str())
            .unwrap_or("browser_error");
        let message = error
            .and_then(|e| e.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("browser operation failed");
        return Err(bridge_err(code, message));
    }
    Ok(envelope.get("data").cloned().unwrap_or(Value::Null))
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn alt_field(value: &Value, primary: &str, fallback: &str) -> String {
    let primary_value = str_field(value, primary);
    if primary_value.is_empty() {
        str_field(value, fallback)
    } else {
        primary_value
    }
}

/// Dispatch a history-navigation `tab_action` and decode the resulting history state.
fn history_action(action: &str, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
    let data = call("tab_action", json!({ "tabId": tab_id, "action": action }))?;
    Ok(BrowserHistoryResult {
        can_go_back: data
            .get("canGoBack")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        can_go_forward: data
            .get("canGoForward")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        url: str_field(&data, "url"),
        title: str_field(&data, "title"),
    })
}

#[async_trait]
impl BrowserBridge for JniBrowserBridge {
    async fn open(&self, request: BrowserOpenRequest) -> Result<BrowserOpenResult, BridgeError> {
        let data = call(
            "open",
            json!({
                "url": request.url,
                "newTab": request.new_tab,
                "tabId": request.tab_id,
                "background": request.background,
                "waitUntil": format!("{:?}", request.wait_until),
                "timeoutMs": request.timeout_ms,
            }),
        )?;
        let tab_id = str_field(&data, "tabId");
        if tab_id.is_empty() {
            return Err(bridge_err("open_failed", "browser did not return a tab id"));
        }
        Ok(BrowserOpenResult {
            tab_id,
            url: str_field(&data, "url"),
            title: str_field(&data, "title"),
        })
    }

    async fn tabs_list(&self) -> Result<Vec<BrowserTabInfo>, BridgeError> {
        let data = call("tabs_list", json!({}))?;
        let tabs = data
            .get("tabs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::with_capacity(tabs.len());
        for tab in tabs {
            let tab_id = str_field(&tab, "tabId");
            if tab_id.is_empty() {
                continue;
            }
            out.push(BrowserTabInfo {
                tab_id,
                url: str_field(&tab, "url"),
                title: str_field(&tab, "title"),
                is_active: tab
                    .get("isActive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                is_agent_busy: tab
                    .get("isAgentBusy")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                screenshot_path: tab
                    .get("thumbnailPath")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
            });
        }
        Ok(out)
    }

    async fn tabs_switch(&self, tab_id: &str) -> Result<BrowserTabInfo, BridgeError> {
        call("tabs_switch", json!({ "tabId": tab_id }))?;
        for tab in self.tabs_list().await? {
            if tab.tab_id == tab_id {
                return Ok(tab);
            }
        }
        Ok(BrowserTabInfo {
            tab_id: tab_id.to_owned(),
            url: String::new(),
            title: String::new(),
            is_active: true,
            is_agent_busy: false,
            screenshot_path: None,
        })
    }

    async fn tabs_close(&self, tab_id: &str) -> Result<(), BridgeError> {
        call("tabs_close", json!({ "tabId": tab_id }))?;
        Ok(())
    }

    async fn go_back(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        history_action("back", tab_id)
    }

    async fn go_forward(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        history_action("forward", tab_id)
    }

    async fn reload(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        history_action("reload", tab_id)
    }

    async fn stop_loading(&self, tab_id: &str) -> Result<BrowserHistoryResult, BridgeError> {
        history_action("stop", tab_id)
    }

    async fn eval_js(
        &self,
        tab_id: &str,
        script: &str,
        timeout_ms: u32,
        await_promise: bool,
    ) -> Result<EvalResult, BridgeError> {
        let data = call(
            "eval",
            json!({
                "tabId": tab_id,
                "script": script,
                "timeoutMs": timeout_ms,
                "awaitPromise": await_promise,
            }),
        )?;
        Ok(EvalResult {
            result_json: str_field(&data, "value"),
            truncated: data
                .get("truncated")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            full_output_path: data
                .get("fullOutputPath")
                .and_then(|v| v.as_str())
                .map(|s| s.to_owned()),
        })
    }

    async fn snapshot(
        &self,
        tab_id: &str,
        max_chars: u32,
        include_screenshot: bool,
    ) -> Result<SnapshotResult, BridgeError> {
        let data = call(
            "snapshot",
            json!({
                "tabId": tab_id,
                "maxChars": max_chars,
                "includeScreenshot": include_screenshot,
            }),
        )?;
        Ok(SnapshotResult {
            url: str_field(&data, "url"),
            title: str_field(&data, "title"),
            dom_outline: str_field(&data, "text"),
            screenshot_path: data
                .get("screenshotPath")
                .and_then(|v| v.as_str())
                .map(|s| s.to_owned()),
            truncated: data
                .get("truncated")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        })
    }

    async fn act(
        &self,
        tab_id: &str,
        actions: Vec<BrowserAction>,
        timeout_ms_per_step: Option<u32>,
    ) -> Result<ActResult, BridgeError> {
        let data = call(
            "act",
            json!({
                "tabId": tab_id,
                "actions": actions,
                "timeoutMsPerStep": timeout_ms_per_step,
            }),
        )?;
        let results = data
            .get("results")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|step| StepResult {
                        step_index: step.get("stepIndex").and_then(|v| v.as_u64()).unwrap_or(0)
                            as usize,
                        action: str_field(step, "action"),
                        success: step
                            .get("success")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true),
                        message: step
                            .get("message")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_owned()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(ActResult {
            completed_steps: data
                .get("completedSteps")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize,
            results,
            page_url: alt_field(&data, "page_url", "pageUrl"),
            page_title: alt_field(&data, "page_title", "pageTitle"),
            error_step: data
                .get("errorStep")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize),
            error_message: data
                .get("errorMessage")
                .and_then(|v| v.as_str())
                .map(|s| s.to_owned()),
        })
    }

    async fn screenshot(
        &self,
        tab_id: &str,
        format: ScreenshotFormat,
        full_page: bool,
    ) -> Result<ScreenshotResult, BridgeError> {
        let data = call(
            "screenshot",
            json!({
                "tabId": tab_id,
                "format": match format {
                    ScreenshotFormat::Png => "png",
                    _ => "jpeg",
                },
                "fullPage": full_page,
            }),
        )?;
        Ok(ScreenshotResult {
            path: str_field(&data, "path"),
            width: data.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            height: data.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            bytes: data.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0),
        })
    }

    async fn console_logs(&self, tab_id: &str, limit: u32) -> Result<Vec<String>, BridgeError> {
        let data = call("console_logs", json!({ "tabId": tab_id, "limit": limit }))?;
        let logs = data
            .get("logs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|entry| match entry {
                        Value::String(s) => s.clone(),
                        other => serde_json::to_string(other).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(logs)
    }

    async fn shutdown(&self) -> Result<(), BridgeError> {
        call("shutdown", json!({}))?;
        Ok(())
    }
}
