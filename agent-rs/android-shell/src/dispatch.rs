//! Action dispatcher: translate [`UiAction`]s into runtime commands, Java
//! callbacks, bridge calls and background filesystem tasks.

use std::thread;

use agent_protocol::AgentCommand;
use agent_runtime::ProviderSetup;
use bridge_api::browser::{BrowserBridge, BrowserOpenRequest};
use bridge_api::terminal::TerminalBridge;
use jni::objects::JValueOwned;
use serde_json::json;
use ui_pages::{BrowserChromeAction, HapticKind, UiAction};

use crate::bootstrap;
use crate::bridges::{JniBrowserBridge, JniTerminalBridge};
use crate::files_controller;
use crate::files_service;
use crate::native_bridge;
use crate::state;

const AGENT_BRIDGE_CLASS: &str = "com/termux/app/agent/AgentNativeBridge";
const TERMINAL_BRIDGE_CLASS: &str = "com/termux/app/agent/TermuxBridgeApi";

/// Dispatch one action list. Blocking operations are pushed onto background
/// threads; the caller keeps its lock only for trivial in-state updates.
pub fn dispatch(actions: Vec<UiAction>) {
    for action in actions {
        dispatch_one(action);
    }
}

fn dispatch_one(action: UiAction) {
    match action {
        UiAction::SendCommand(cmd) => send_command(cmd),
        UiAction::RequestPageSwitch(page) => request_page_switch(slot_for_page(page)),
        UiAction::OpenBrowserTab { url, background } => {
            if let Some(url) = url {
                open_browser_tab(url, background);
            }
        }
        UiAction::ShowBrowserTab(id) => show_browser_tab(id),
        UiAction::CloseBrowserTab(id) => close_browser_tab(id),
        UiAction::Haptic(kind) => haptic(kind),
        UiAction::Invalidate => {}
        UiAction::CopyToClipboard(text) => copy_to_clipboard(text),
        UiAction::OpenFilePreview(path) => files_service::open_preview(path),
        UiAction::FilesOpenEditor { path } => files_service::open_editor(path),
        UiAction::FilesOpenHex { path } => files_service::open_hex(path),
        UiAction::FilesEditorSave {
            path,
            target_path,
            text,
            encoding,
            newline,
        } => files_service::save_editor(path, target_path, text, encoding, newline),
        UiAction::FilesEditorSearch { .. } => {
            // Find / replace runs on the editor buffer owned by the page layer;
            // the host only records the request for the log.
            tracing::debug!(target: "android_shell", "editor search handled in page layer");
        }
        UiAction::FilesEditorGotoLine { .. } => {
            // Caret movement is local to the editor overlay.
        }
        UiAction::FilesHexSave {
            path,
            target_path,
            bytes,
        } => files_service::save_hex(path, target_path, bytes),
        UiAction::FilesHexRequestChunk { path, offset } => {
            files_service::request_hex_chunk(path, offset)
        }
        UiAction::FilesArchiveEnter { archive, entry } => {
            files_service::archive_enter(archive, entry)
        }
        UiAction::FilesArchiveExtract {
            archive,
            indices,
            target_dir,
            keep_structure,
        } => files_service::archive_extract(archive, indices, target_dir, keep_structure),
        UiAction::FilesArchivePreview { archive, entry } => {
            files_service::archive_preview(archive, entry)
        }
        UiAction::FilesToolchainRun {
            op,
            target,
            clone_label,
            clone_suffix,
        } => files_service::toolchain_run(op, target, clone_label, clone_suffix),
        UiAction::FilesToolchainInstall { tool } => files_service::toolchain_install(tool),
        UiAction::FilesTaskControl { task_id, op } => files_service::task_control(task_id, op),
        UiAction::FilesTaskDetails { task_id } => files_service::task_details(task_id),
        UiAction::FilesTaskClearDone => files_service::task_clear_done(),
        UiAction::FilesConflictResolve {
            conflict_id,
            decision,
            apply_to_all,
        } => files_service::conflict_resolve(conflict_id, decision, apply_to_all),
        UiAction::FilesTrashOp { op, indices } => files_service::trash_op(op, indices),
        UiAction::FilesRenameBatchExecute { rule } => files_service::rename_execute(rule),
        UiAction::FilesRenameBatchCancel => files_service::rename_cancel(),
        UiAction::FilesTransferAcrossPanes { pane, indices, op } => {
            files_service::transfer_across_panes(pane, indices, op)
        }
        UiAction::InsertAgentAttachment { path } => files_service::insert_attachment(path),
        UiAction::FilesChannelRetry => files_service::channel_reprobe(),
        UiAction::RespondUiPrompt { prompt_id, value } => {
            send_command(AgentCommand::RespondUiPrompt { prompt_id, value });
        }
        UiAction::FilesOperation { pane, op, indices } => {
            thread::spawn(move || {
                let state = state::lock();
                let Some(state) = state.as_ref() else { return };
                files_controller::run_task(
                    state,
                    files_controller::FilesTask::Operation { pane, op, indices },
                );
            });
        }
        UiAction::FilesNavigate { pane, path } => {
            thread::spawn(move || {
                let state = state::lock();
                let Some(state) = state.as_ref() else { return };
                files_controller::run_task(
                    state,
                    files_controller::FilesTask::Navigate { pane, path },
                );
            });
        }
        UiAction::TerminalSwitch(index) => terminal_switch(index),
        UiAction::TerminalNew => terminal_new(),
        UiAction::TerminalKey(label) => terminal_key(label),
        UiAction::BrowserChrome(chrome) => dispatch_chrome(chrome),
        UiAction::RequestSnapshot => refresh_snapshot(),
        UiAction::SaveProviderSetup {
            name,
            api,
            base_url,
            api_key,
            model_id,
        } => save_provider_setup(name, api, base_url, api_key, model_id),
        UiAction::ClosePanel => notify_page(1),
        UiAction::RequestSkillContent { name } => request_skill_content(name),
    }
}

/// Map a self-drawn page id to the outer pager slot (0..3).
fn slot_for_page(page: i32) -> i32 {
    match page {
        1 => 0,
        50 => 1,
        3 => 2,
        4 => 3,
        other => other,
    }
}

/// Ask the Java side to move the outer pager to a slot.
pub fn request_page_switch(slot: i32) {
    native_bridge::with_attached(|env| {
        native_bridge::call_static_void(
            env,
            AGENT_BRIDGE_CLASS,
            "onRequestPageSwitch",
            "(I)V",
            &[JValueOwned::Int(slot)],
        );
    });
}

/// Notify Java that a self-drawn page should be redrawn.
pub fn notify_page(page: i32) {
    native_bridge::with_attached(|env| {
        native_bridge::call_static_void(
            env,
            AGENT_BRIDGE_CLASS,
            "onUiInvalidate",
            "(I)V",
            &[JValueOwned::Int(page)],
        );
    });
}

fn haptic(kind: HapticKind) {
    let duration_ms = match kind {
        HapticKind::Light => 10,
        HapticKind::Toggle => 15,
        HapticKind::Pane => 20,
        HapticKind::Medium => 30,
    };
    native_bridge::with_attached(|env| {
        native_bridge::call_static_void(
            env,
            AGENT_BRIDGE_CLASS,
            "onHapticFeedback",
            "(I)V",
            &[JValueOwned::Int(duration_ms)],
        );
    });
}

fn copy_to_clipboard(text: String) {
    native_bridge::with_attached(move |env| {
        let Some(arg) = native_bridge::owned_string(env, &text) else {
            return;
        };
        native_bridge::call_static_void(
            env,
            AGENT_BRIDGE_CLASS,
            "onCopyToClipboard",
            "(Ljava/lang/String;)V",
            &[arg],
        );
    });
}

fn send_command(cmd: AgentCommand) {
    thread::spawn(move || {
        let state = state::lock();
        let Some(state) = state.as_ref() else { return };
        let Some(handle) = state.handle.clone() else {
            return;
        };
        let reply = handle.send_command_blocking(cmd);
        process_reply(&reply);
    });
}

/// Post-process a command reply: open a panel carried by `uiAction`, surface a
/// failure notice, and flip back to the setup card when the model is unconfigured.
/// Runs under short UiApp locks; never blocks on IO or the runtime.
pub fn process_reply(reply: &agent_runtime::CommandReply) {
    if reply.ok {
        if let Some(panel) = reply
            .data
            .get("uiAction")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if is_known_panel(panel) {
                let state = state::lock();
                if let Some(state) = state.as_ref() {
                    let switched = state
                        .app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .open_panel_for_action(panel);
                    if switched {
                        notify_page(1);
                    }
                }
            }
        }
        return;
    }

    let error = reply.error.as_ref();
    let code = error.map(|e| e.code.as_str()).unwrap_or("");
    let message = error
        .map(|e| e.message.clone())
        .unwrap_or_else(|| "命令执行失败".to_owned());
    files_controller::post_notice(&message);

    if code == "model_config" {
        let state = state::lock();
        if let Some(state) = state.as_ref() {
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_setup_required(true);
            notify_page(1);
        }
    }
}

fn open_browser_tab(url: String, background: bool) {
    thread::spawn(move || {
        let browser = JniBrowserBridge;
        let request = BrowserOpenRequest {
            url,
            new_tab: true,
            tab_id: None,
            background,
            wait_until: Default::default(),
            timeout_ms: None,
        };
        match futures::executor::block_on(browser.open(request)) {
            Ok(result) if !background => {
                native_bridge::with_attached(|env| {
                    let Some(arg) = native_bridge::owned_string(env, &result.tab_id) else {
                        return;
                    };
                    native_bridge::call_static_void(
                        env,
                        AGENT_BRIDGE_CLASS,
                        "onOpenBrowserTab",
                        "(Ljava/lang/String;)V",
                        &[arg],
                    );
                });
            }
            Err(err) => files_controller::post_notice(&format!("打开浏览器失败：{err}")),
            _ => {}
        }
    });
}

fn show_browser_tab(id: String) {
    thread::spawn(move || {
        let browser = JniBrowserBridge;
        if futures::executor::block_on(browser.tabs_switch(&id)).is_ok() {
            native_bridge::with_attached(|env| {
                let Some(arg) = native_bridge::owned_string(env, &id) else {
                    return;
                };
                native_bridge::call_static_void(
                    env,
                    AGENT_BRIDGE_CLASS,
                    "onOpenBrowserTab",
                    "(Ljava/lang/String;)V",
                    &[arg],
                );
            });
        }
    });
}

fn close_browser_tab(id: String) {
    thread::spawn(move || {
        let browser = JniBrowserBridge;
        let _ = futures::executor::block_on(browser.tabs_close(&id));
    });
}

fn terminal_switch(index: usize) {
    let state = state::lock();
    let Some(state) = state.as_ref() else { return };
    state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .terminal_switch(index);
    let sessions = state
        .terminal_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(session) = sessions.get(index) else {
        return;
    };
    native_bridge::with_attached(|env| {
        let Some(arg) = native_bridge::owned_string(env, &session.id) else {
            return;
        };
        native_bridge::call_static_void(
            env,
            TERMINAL_BRIDGE_CLASS,
            "setForegroundSession",
            "(Ljava/lang/String;)V",
            &[arg],
        );
    });
}

fn terminal_new() {
    thread::spawn(|| {
        let terminal = JniTerminalBridge;
        let _ = futures::executor::block_on(terminal.create_session(None, None));
    });
}

fn terminal_key(label: String) {
    let state = state::lock();
    let Some(state) = state.as_ref() else { return };
    let sessions = state
        .terminal_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(session) = sessions
        .iter()
        .find(|s| s.is_current_foreground)
        .or_else(|| sessions.first())
    else {
        return;
    };
    let id = session.id.clone();
    thread::spawn(move || {
        let terminal = JniTerminalBridge;
        let _ = futures::executor::block_on(terminal.send_keys(&id, &[label]));
    });
}

fn dispatch_chrome(chrome: BrowserChromeAction) {
    let state = state::lock();
    let Some(state) = state.as_ref() else { return };
    let mode = state.mode;

    if mode == 1 {
        if let Some(json) = browser_action_json(&chrome) {
            let state = state::lock();
            if let Some(state) = state.as_ref() {
                state
                    .browser_queue
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push_back(json);
            }
        }
        return;
    }

    // Main process: fullscreen chrome actions primarily apply to the
    // :browser render process; panel-level chrome is handled by the reducer.
    // History back/forward/reload are wired to the browser bridge in a later
    // cut (the current BrowserBridge trait has no history-nav method).
    let _ = chrome;
}

fn browser_action_json(chrome: &BrowserChromeAction) -> Option<String> {
    let value = match chrome {
        BrowserChromeAction::Back => json!({ "action": "back" }),
        BrowserChromeAction::Forward => json!({ "action": "forward" }),
        BrowserChromeAction::Reload => json!({ "action": "reload" }),
        BrowserChromeAction::CloseTab => json!({ "action": "close_tab" }),
        BrowserChromeAction::OpenTabs => json!({ "action": "toggle_tabs" }),
        BrowserChromeAction::Bookmarks | BrowserChromeAction::Menu => return None,
    };
    serde_json::to_string(&value).ok()
}

fn refresh_snapshot() {
    thread::spawn(|| {
        let state = state::lock();
        let Some(state) = state.as_ref() else { return };
        let Some(handle) = state.handle.clone() else {
            return;
        };
        let snapshot = futures::executor::block_on(handle.snapshot());
        let state = state::lock();
        let Some(state) = state.as_ref() else { return };
        state
            .app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_snapshot(snapshot);
        notify_page(1);
    });
}

/// Persist a provider setup off the UI thread, then refresh the settings
/// summary and model picker. A blank `api_key` keeps the already stored key.
fn save_provider_setup(
    name: String,
    api: String,
    base_url: String,
    api_key: String,
    model_id: String,
) {
    thread::spawn(move || {
        let state = state::lock();
        let Some(state) = state.as_ref() else { return };
        let Some(handle) = state.handle.clone() else {
            return;
        };
        let paths = state.paths.clone();

        let stored = bootstrap::load_config(&paths).and_then(|config| config.api_key(&name));
        let api_key = effective_api_key(&api_key, stored);

        let setup = ProviderSetup {
            name,
            api,
            base_url,
            api_key,
            model_id,
        };
        let reply = futures::executor::block_on(handle.apply_provider_setup(setup));

        let state = state::lock();
        let Some(state) = state.as_ref() else { return };

        if reply.ok {
            let config = bootstrap::load_config(&paths);
            let (provider, model, base_url, has_api_key) = config
                .as_ref()
                .map(bootstrap::settings_summary)
                .unwrap_or_default();
            let model_options = config
                .as_ref()
                .map(bootstrap::model_options_from_config)
                .unwrap_or_default();
            let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
            guard.set_setup_required(false);
            guard.set_settings_summary(provider, model, base_url, has_api_key);
            guard.set_model_options(model_options);
            drop(guard);
            notify_page(1);
        } else {
            let message = reply
                .error
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_else(|| "配置保存失败".to_owned());
            files_controller::post_notice(&message);
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_setup_required(true);
            notify_page(1);
        }
    });
}

/// Resolve the effective API key: a blank typed value keeps the stored key.
fn effective_api_key(typed: &str, stored: Option<String>) -> String {
    if typed.is_empty() {
        stored.unwrap_or_default()
    } else {
        typed.to_owned()
    }
}

/// Panel actions recognized by the agent page facade (mirrors `open_panel_for_action`).
const KNOWN_PANELS: [&str; 5] = [
    "open_model_panel",
    "open_tree_panel",
    "open_tools_panel",
    "open_skills_panel",
    "open_settings_panel",
];

/// Whether a runtime `uiAction` names a known openable panel.
fn is_known_panel(action: &str) -> bool {
    KNOWN_PANELS.contains(&action)
}

/// Read a skill's full text off the UI thread and feed it to the skills panel.
fn request_skill_content(name: String) {
    let registry = {
        let state = state::lock();
        match state.as_ref() {
            Some(state) => state.skills.clone(),
            None => return,
        }
    };

    let content = match registry.read_content(&name) {
        Some(text) => Some((name.clone(), text)),
        None => Some((name, "未找到该技能内容".to_owned())),
    };

    let state = state::lock();
    if let Some(state) = state.as_ref() {
        state
            .app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_skill_content(content);
        notify_page(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_api_key_keeps_stored() {
        assert_eq!(effective_api_key("", Some("secret".into())), "secret");
        assert_eq!(effective_api_key("", None), "");
    }

    #[test]
    fn typed_api_key_wins_over_stored() {
        assert_eq!(effective_api_key("fresh", Some("stored".into())), "fresh");
    }

    #[test]
    fn panel_names_are_known() {
        for panel in KNOWN_PANELS {
            assert!(is_known_panel(panel));
        }
        assert!(!is_known_panel("open_unknown_panel"));
        assert!(!is_known_panel(""));
    }

    #[test]
    fn provider_setup_carries_action_fields() {
        let setup = ProviderSetup {
            name: "openai".into(),
            api: "openai-chat".into(),
            base_url: "https://api.example/v1".into(),
            api_key: "".into(),
            model_id: "gpt-x".into(),
        };
        assert_eq!(setup.name, "openai");
        assert_eq!(setup.api, "openai-chat");
        assert_eq!(setup.model_id, "gpt-x");
        assert!(setup.api_key.is_empty());
    }
}
