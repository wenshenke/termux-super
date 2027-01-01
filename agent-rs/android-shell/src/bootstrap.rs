//! Runtime assembly, initial UI seeding and the event pump thread.

use std::sync::Arc;

use agent_protocol::{AgentCommand, AgentEvent, AgentEventPayload};
use agent_runtime::{AgentRuntime, ModelsBackend, RuntimeError};
use bridge_api::{BrowserBridge, HostBridges, TerminalBridge};
use session_store::config::ConfigStore;
use session_store::paths::AgentPaths;
use session_store::skills::SkillRegistry;
use ui_pages::{BrowserTabView, ModelOption, SkillListItem, TerminalSessionView, UiApp};

use crate::bridges::{AndroidShellRunner, JniBrowserBridge, JniFilesUiBridge, JniTerminalBridge};
use crate::dispatch;
use crate::fallback_models::fallback_backend;
use crate::files_controller;
use crate::native_bridge;
use crate::state::ShellPaths;

type MutexApp = std::sync::Mutex<UiApp>;

/// Assembled runtime bundle handed back to the shell state.
type RuntimeAssembly = (
    Arc<AgentRuntime>,
    agent_runtime::AgentSessionHandle,
    Vec<ModelOption>,
    bool,
    Arc<dyn bridge_api::ShellRunner>,
);

/// Assemble the kernel runtime from the host directories.
///
/// Returns the runtime, the session handle and the model options to preload.
/// A missing / empty model configuration degrades to the fallback backend
/// instead of aborting startup.
pub fn assemble_runtime(paths: &ShellPaths) -> Result<RuntimeAssembly, RuntimeError> {
    let agent_paths = AgentPaths::new(paths.home_dir.join(".pi-agent"));

    let config = ConfigStore::with_paths(agent_paths.clone()).ok();
    let (models, model_options, degraded): (ModelsBackend, Vec<ModelOption>, bool) = match &config {
        Some(store) => match agent_runtime::registry_from_config(store) {
            Ok(backend) => {
                let options = model_options_from(&*backend.resolver);
                if options.is_empty() {
                    (fallback_backend(), Vec::new(), true)
                } else {
                    (backend, options, false)
                }
            }
            Err(_) => (fallback_backend(), Vec::new(), true),
        },
        None => (fallback_backend(), Vec::new(), true),
    };

    let shell: Arc<dyn bridge_api::ShellRunner> = Arc::new(AndroidShellRunner::new(
        paths.home_dir.to_string_lossy().into_owned(),
        paths.prefix_dir.to_string_lossy().into_owned(),
    ));
    let shell_out = shell.clone();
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
    Ok((runtime, handle, model_options, degraded, shell_out))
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

/// Build model options straight from the persisted models document (used after a
/// provider setup persists and the active backend has been rebuilt).
pub fn model_options_from_config(store: &ConfigStore) -> Vec<ModelOption> {
    let mut options = Vec::new();
    for provider in &store.models().providers {
        for model in &provider.models {
            options.push(ModelOption {
                provider: provider.name.clone(),
                model_id: model.id.clone(),
                label: model.name.clone().unwrap_or(model.id.clone()),
            });
        }
    }
    options
}

/// Resolved persisted provider summary for the settings panel.
///
/// Returns `(provider, model, base_url, has_api_key)`. Empty strings mark a
/// missing / unset value; the UI panel renders placeholders accordingly.
pub fn settings_summary(store: &ConfigStore) -> (String, String, String, bool) {
    let settings = store.settings();
    let provider = settings
        .default_provider
        .clone()
        .or_else(|| store.models().providers.first().map(|p| p.name.clone()))
        .unwrap_or_default();
    let model = settings
        .default_model
        .clone()
        .or_else(|| {
            store
                .models()
                .providers
                .iter()
                .find(|p| p.name == provider)
                .and_then(|p| p.models.first().map(|m| m.id.clone()))
        })
        .unwrap_or_default();
    let base_url = store
        .models()
        .provider(&provider)
        .and_then(|p| p.base_url.clone())
        .unwrap_or_default();
    let has_api_key = store.api_key(&provider).is_some();
    (provider, model, base_url, has_api_key)
}

/// Discover the installed skill registry over the user-level and bundled dirs,
/// mirroring the runtime's own directory resolution.
pub fn build_registry(paths: &ShellPaths) -> SkillRegistry {
    let agent_paths = AgentPaths::new(paths.home_dir.join(".pi-agent"));
    let bundled = [paths.files_dir.join("skills")];
    let mut registry = SkillRegistry::new(agent_paths.skills_dir(), bundled.to_vec(), Vec::new());
    let _ = registry.discover();
    registry
}

/// List discovered skills for the skills panel (non-empty names only).
///
/// The registry exposes only its aggregate `index_text`; parse that line format
/// (`- name: description — absolute path`) to reconstruct the public list.
pub fn skill_list(registry: &SkillRegistry) -> Vec<SkillListItem> {
    let mut items = Vec::new();
    for line in registry.index_text().lines() {
        let Some(rest) = line.strip_prefix("- ") else {
            continue;
        };
        let (name, rest) = match rest.split_once(": ") {
            Some((name, rest)) => (name.to_owned(), rest),
            None => (rest.to_owned(), ""),
        };
        if name.is_empty() {
            continue;
        }
        let description = rest
            .rsplit_once(" — ")
            .map(|(desc, _)| desc.to_owned())
            .unwrap_or_else(|| rest.to_owned());
        let description = if description == "(no description)" {
            String::new()
        } else {
            description
        };
        items.push(SkillListItem { name, description });
    }
    items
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

    let config = load_config(&state.paths);
    let (provider, model, base_url, has_api_key) =
        config.as_ref().map(settings_summary).unwrap_or_default();
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    guard.set_setup_required(state.degraded);
    guard.set_settings_summary(provider, model, base_url, has_api_key);
    guard.set_skill_list(skill_list(&state.skills));
    drop(guard);

    let links = files_controller::quick_links(&state.paths);
    state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_files_quick_links(links);

    feed_terminal_sessions(state);
    feed_browser_tabs(&state.app);
}

/// Load the persisted config documents; missing / corrupt files fall back to
/// defaults, mirroring the runtime's tolerant loading.
pub fn load_config(paths: &ShellPaths) -> Option<ConfigStore> {
    let agent_paths = AgentPaths::new(paths.home_dir.join(".pi-agent"));
    ConfigStore::with_paths(agent_paths).ok()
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
    let run_state_changed: Option<bool> = match &event.payload {
        AgentEventPayload::AgentStart => Some(true),
        AgentEventPayload::AgentEnd { .. } => Some(false),
        _ => None,
    };
    if let Some(running) = run_state_changed {
        native_bridge::with_attached(|env| {
            let arg = jni::sys::jboolean::from(running);
            native_bridge::call_static_void(
                env,
                "com/termux/app/agent/AgentNativeBridge",
                "onAgentRunState",
                "(Z)V",
                &[jni::objects::JValueOwned::Bool(arg)],
            );
        });
    }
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
