//! Runtime assembly, initial UI seeding and the event pump thread.

use std::sync::Arc;

use agent_protocol::{AgentCommand, AgentEvent, AgentEventPayload};
use agent_runtime::{AgentRuntime, ModelsBackend, RuntimeError};
use bridge_api::{BrowserBridge, HostBridges, TerminalBridge};
use session_store::paths::AgentPaths;
use ui_pages::{BrowserTabView, ModelOption, TerminalSessionView, UiApp};

use crate::bridges::{AndroidShellRunner, JniBrowserBridge, JniFilesUiBridge, JniTerminalBridge};
use crate::dispatch;
use crate::fallback_models::fallback_backend;
use crate::files_controller;
use crate::native_bridge;
use crate::state::ShellPaths;

type MutexApp = std::sync::Mutex<UiApp>;

/// Assemble the kernel runtime from the host directories.
///
/// Returns the runtime, the session handle and the model options to preload.
/// A missing / empty model configuration degrades to the fallback backend
/// instead of aborting startup.
pub fn assemble_runtime(
    paths: &ShellPaths,
) -> Result<
    (
        Arc<AgentRuntime>,
        agent_runtime::AgentSessionHandle,
        Vec<ModelOption>,
    ),
    RuntimeError,
> {
    let agent_paths = AgentPaths::new(paths.home_dir.join(".pi-agent"));

    let config = session_store::config::ConfigStore::with_paths(agent_paths.clone()).ok();
    let (models, model_options): (ModelsBackend, Vec<ModelOption>) = match &config {
        Some(store) => match agent_runtime::registry_from_config(store) {
            Ok(backend) => {
                let options = model_options_from(&*backend.resolver);
                if options.is_empty() {
                    (fallback_backend(), Vec::new())
                } else {
                    (backend, options)
                }
            }
            Err(_) => (fallback_backend(), Vec::new()),
        },
        None => (fallback_backend(), Vec::new()),
    };

    let shell = Arc::new(AndroidShellRunner::new(
        paths.home_dir.to_string_lossy().into_owned(),
        paths.prefix_dir.to_string_lossy().into_owned(),
    ));
    let terminal = Arc::new(JniTerminalBridge);
    let browser = Arc::new(JniBrowserBridge);
    let files_ui = Arc::new(JniFilesUiBridge);

    let bundled_skills_dir = paths.files_dir.join("skills");
    let external_extensions_dir = agent_paths.extensions_dir();
    let default_cwd = paths.home_dir.clone();
    let initial_session_file = latest_session(&agent_paths);

    let options = agent_runtime::RuntimeOptions {
        paths: agent_paths,
        bridges: HostBridges {
            shell,
            terminal,
            browser,
            files_ui,
        },
        models,
        bundled_skills_dir: Some(bundled_skills_dir),
        external_extensions_dir: Some(external_extensions_dir),
        default_cwd,
        initial_session_file,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    };

    let runtime = AgentRuntime::new(options)?;
    let handle = runtime.handle();
    Ok((runtime, handle, model_options))
}

fn model_options_from(
    resolver: &(impl agent_core::model::ModelResolver + ?Sized),
) -> Vec<ModelOption> {
    resolver
        .list_models()
        .into_iter()
        .map(|info| ModelOption {
            provider: info.provider,
            model_id: info.model_id.clone(),
            label: info.display_name.clone().unwrap_or(info.model_id),
        })
        .collect()
}

fn latest_session(paths: &AgentPaths) -> Option<std::path::PathBuf> {
    let (entries, _) = session_store::session::list_sessions(&paths.sessions_dir(), 1, 0);
    entries
        .into_iter()
        .next()
        .map(|entry| std::path::PathBuf::from(entry.file_path))
        .filter(|p| p.exists())
}

/// Seed the UI with the current snapshot and reference data. Runs on the
/// calling (init) thread; runtime replies are awaited via `block_on`.
pub fn bootstrap(state: &crate::state::ShellState) {
    let handle = match &state.handle {
        Some(handle) => handle.clone(),
        None => return,
    };

    let snapshot = futures::executor::block_on(handle.snapshot());
    {
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.set_snapshot(snapshot);
    }

    feed_session_list(&handle, &state.app);
    feed_tool_list(&handle, &state.app);

    let model_options = state.model_options.clone();
    state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_model_options(model_options);

    let links = files_controller::quick_links(&state.paths);
    state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_files_quick_links(links);

    feed_terminal_sessions(state);
    feed_browser_tabs(&state.app);
}

fn feed_session_list(handle: &agent_runtime::AgentSessionHandle, app: &MutexApp) {
    let reply = handle.send_command_blocking(AgentCommand::ListSessions {
        limit: None,
        offset: None,
    });
    if !reply.ok {
        return;
    }
    let sessions: Vec<agent_protocol::SessionIndexEntry> = reply
        .data
        .get("sessions")
        .cloned()
        .map(|v| serde_json::from_value(v).unwrap_or_default())
        .unwrap_or_default();
    app.lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_session_list(sessions);
}

fn feed_tool_list(handle: &agent_runtime::AgentSessionHandle, app: &MutexApp) {
    let reply = handle.send_command_blocking(AgentCommand::ListRegisteredTools);
    if !reply.ok {
        return;
    }
    let tools: Vec<agent_protocol::RegisteredToolInfo> = reply
        .data
        .get("tools")
        .cloned()
        .map(|v| serde_json::from_value(v).unwrap_or_default())
        .unwrap_or_default();
    app.lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_tool_list(tools);
}

fn feed_terminal_sessions(state: &crate::state::ShellState) {
    let terminal = JniTerminalBridge;
    let sessions = futures::executor::block_on(terminal.list_sessions()).unwrap_or_default();
    let views: Vec<TerminalSessionView> = sessions
        .iter()
        .map(|session| TerminalSessionView {
            title: session.title.clone(),
            process: session.cwd_or_process.clone(),
        })
        .collect();
    files_controller::cache_terminal(state, sessions);
    state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_terminal_sessions(views);
}

fn feed_browser_tabs(app: &MutexApp) {
    let browser = JniBrowserBridge;
    let tabs = futures::executor::block_on(browser.tabs_list()).unwrap_or_default();
    let views: Vec<BrowserTabView> = tabs
        .into_iter()
        .map(|tab| BrowserTabView {
            id: tab.tab_id,
            title: tab.title,
            url: tab.url,
            agent_controlled: tab.is_agent_busy,
            thumbnail_path: tab.screenshot_path,
        })
        .collect();
    app.lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_browser_tabs(views);
}

/// Spawn the event pump: subscribes to runtime events, applies them to the UI,
/// dispatches resulting actions and forwards the event envelope to Java.
pub fn spawn_pump(handle: agent_runtime::AgentSessionHandle) {
    std::thread::spawn(move || {
        let mut receiver = handle.subscribe_events();
        loop {
            let event = futures::executor::block_on(receiver.recv());
            match event {
                Ok(event) => pump_event(event),
                Err(_) => break,
            }
        }
    });
}

fn pump_event(event: AgentEvent) {
    let envelope = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_owned());
    let state = crate::state::lock();
    let Some(state) = state.as_ref() else { return };
    let actions = {
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        guard.apply_event(event)
    };
    dispatch::dispatch(actions);

    native_bridge::with_attached(|env| {
        let Some(arg) = native_bridge::owned_string(env, &envelope) else {
            return;
        };
        native_bridge::call_static_void(
            env,
            "com/termux/app/agent/AgentNativeBridge",
            "onAgentEvent",
            "(Ljava/lang/String;)V",
            &[arg],
        );
    });

    // All kernel events feed the Agent page; other surfaces refresh from their
    // own bridge callbacks / explicit refreshes.
    dispatch::notify_page(1);
}

/// Keep the payload type referenced (kept for payload-driven extension hooks).
#[allow(dead_code)]
fn _payload_ref(_: &AgentEventPayload) {}
