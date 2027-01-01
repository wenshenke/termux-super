//! Terminal bridge over JNI static methods of `TermuxBridgeApi`.

use async_trait::async_trait;
use bridge_api::error::BridgeError;
use bridge_api::terminal::{
    CreatedTerminalSession, ScreenReading, TerminalBridge, TerminalSessionInfo,
};
use jni::objects::JValueOwned;
use serde_json::Value;

use crate::native_bridge;

const TERMINAL_CLASS: &str = "com/termux/app/agent/TermuxBridgeApi";

/// JNI-backed [`TerminalBridge`].
pub struct JniTerminalBridge;

fn bridge_err(code: &str, message: impl Into<String>) -> BridgeError {
    BridgeError::new(code, message)
}

fn jni_string<'local>(env: &mut jni::JNIEnv<'local>, text: &str) -> Option<JValueOwned<'local>> {
    native_bridge::owned_string(env, text)
}

#[async_trait]
impl TerminalBridge for JniTerminalBridge {
    async fn list_sessions(&self) -> Result<Vec<TerminalSessionInfo>, BridgeError> {
        let ready = native_bridge::with_attached(|env| {
            native_bridge::call_static_bool(env, TERMINAL_CLASS, "isReady", "()Z", &[])
        })
        .unwrap_or(false);
        if !ready {
            return Err(bridge_err(
                "not_connected",
                "terminal service is not attached",
            ));
        }

        let json = native_bridge::with_attached(|env| {
            native_bridge::call_static_string(
                env,
                TERMINAL_CLASS,
                "listSessionsJson",
                "()Ljava/lang/String;",
                &[],
            )
        })
        .flatten()
        .ok_or_else(|| bridge_err("jni", "listSessionsJson call failed"))?;

        let arr: Vec<Value> = serde_json::from_str(json.as_str())
            .map_err(|e| bridge_err("decode", format!("session list JSON: {e}")))?;
        let mut sessions = Vec::with_capacity(arr.len());
        for item in arr {
            let id = item
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            if id.is_empty() {
                continue;
            }
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            let cwd = item
                .get("cwd")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            let pid = item.get("pid").and_then(|v| v.as_u64()).map(|v| v as u32);
            let is_foreground = item
                .get("isForeground")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            sessions.push(TerminalSessionInfo {
                id,
                title,
                cwd_or_process: cwd,
                is_current_foreground: is_foreground,
                pid,
                rows: 0,
                cols: 0,
            });
        }
        Ok(sessions)
    }

    async fn create_session(
        &self,
        command: Option<&str>,
        label: Option<&str>,
    ) -> Result<CreatedTerminalSession, BridgeError> {
        let cwd = label.unwrap_or_default();
        let cmd = command.unwrap_or_default();
        let json = native_bridge::with_attached(move |env| {
            let cwd_arg = jni_string(env, cwd)?;
            let cmd_arg = jni_string(env, cmd)?;
            native_bridge::call_static_string(
                env,
                TERMINAL_CLASS,
                "createSession",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[cwd_arg, cmd_arg],
            )
        })
        .flatten()
        .ok_or_else(|| bridge_err("jni", "createSession call failed"))?;
        let value: Value = serde_json::from_str(json.as_str())
            .map_err(|e| bridge_err("decode", format!("create session JSON: {e}")))?;
        let session_id = value
            .get("sessionId")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        if session_id.is_empty() {
            return Err(bridge_err(
                "create_failed",
                "terminal session was not created",
            ));
        }
        Ok(CreatedTerminalSession {
            session_id,
            title: String::new(),
        })
    }

    async fn send_text(&self, session_id: &str, text: &str) -> Result<usize, BridgeError> {
        let id = session_id.to_owned();
        let payload = text.to_owned();
        let payload_len = payload.len();
        let ok = native_bridge::with_attached(move |env| {
            let id_arg = jni_string(env, &id)?;
            let text_arg = jni_string(env, &payload)?;
            Some(native_bridge::call_static_bool(
                env,
                TERMINAL_CLASS,
                "sendText",
                "(Ljava/lang/String;Ljava/lang/String;)Z",
                &[id_arg, text_arg],
            ))
        })
        .flatten()
        .unwrap_or(false);
        if ok {
            Ok(payload_len)
        } else {
            Err(bridge_err(
                "send_failed",
                "write to terminal session failed",
            ))
        }
    }

    async fn send_keys(&self, session_id: &str, keys: &[String]) -> Result<(), BridgeError> {
        let mut payload = String::new();
        for key in keys {
            payload.push_str(&key_text(key));
        }
        if payload.is_empty() {
            return Ok(());
        }
        self.send_text(session_id, &payload).await?;
        Ok(())
    }

    async fn read_screen(
        &self,
        session_id: &str,
        _scrollback_lines: u32,
        max_chars: u32,
    ) -> Result<ScreenReading, BridgeError> {
        let id = session_id.to_owned();
        let text = native_bridge::with_attached(move |env| {
            let id_arg = jni_string(env, &id)?;
            let chars_arg = JValueOwned::Int(max_chars as i32);
            native_bridge::call_static_string(
                env,
                TERMINAL_CLASS,
                "getSessionText",
                "(Ljava/lang/String;I)Ljava/lang/String;",
                &[id_arg, chars_arg],
            )
        })
        .flatten()
        .ok_or_else(|| bridge_err("jni", "getSessionText call failed"))?;
        Ok(ScreenReading {
            text,
            cursor_col: 0,
            cursor_row: 0,
            rows: 0,
            cols: 0,
            title: String::new(),
            truncated: false,
        })
    }

    async fn close_session(&self, session_id: &str) -> Result<(), BridgeError> {
        let id = session_id.to_owned();
        let ok = native_bridge::with_attached(move |env| {
            let id_arg = jni_string(env, &id)?;
            Some(native_bridge::call_static_bool(
                env,
                TERMINAL_CLASS,
                "closeSession",
                "(Ljava/lang/String;)Z",
                &[id_arg],
            ))
        })
        .flatten()
        .unwrap_or(false);
        if ok {
            Ok(())
        } else {
            Err(bridge_err("close_failed", "close terminal session failed"))
        }
    }
}

/// Translate a named key to the raw bytes fed to the PTY.
fn key_text(key: &str) -> String {
    match key {
        "enter" => "\n".to_owned(),
        "esc" | "escape" => "\x1b".to_owned(),
        "tab" => "\t".to_owned(),
        "up" => "\x1b[A".to_owned(),
        "down" => "\x1b[B".to_owned(),
        "right" => "\x1b[C".to_owned(),
        "left" => "\x1b[D".to_owned(),
        "home" => "\x1b[H".to_owned(),
        "end" => "\x1b[F".to_owned(),
        "pgup" => "\x1b[5~".to_owned(),
        "pgdn" => "\x1b[6~".to_owned(),
        other => {
            if let Some(rest) = other.strip_prefix("ctrl+") {
                if let Some(ch) = rest.chars().next() {
                    let code = ch.to_ascii_lowercase() as u8;
                    if code.is_ascii_lowercase() {
                        return ((code - b'a' + 1) as char).to_string();
                    }
                }
            }
            other.to_owned()
        }
    }
}
