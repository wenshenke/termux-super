//! The agent runtime: command dispatcher, session lifecycle, run orchestration,
//! snapshot assembly and the actor thread model.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock as StdRwLock};

use agent_core::context::{resolve_active_tools, AgentContext, AgentLoopConfig};
use agent_core::hooks::EventSink;
use agent_core::prompt::default_prompt_parts;
use agent_core::queue::{AgentQueues, QueueMode};
use agent_core::tools::{BashSettings, ToolRegistry};
use agent_core::{run_agent_loop, run_agent_loop_continue, AgentLoopOutcome, FileMutationQueue};
use agent_protocol::{
    AgentCommand, AgentEvent, AgentEventPayload, AgentMessage, ImageAttachment, QueueKind,
    RunState, SessionSnapshot, ThinkingLevel, Usage, UsageSummary,
};
use bridge_api::ShellRunner;
use extension_host::services::{HostServices, UiPromptRegistry};
use extension_host::{ExtensionHost, ExternalConfig, InputResolution};
use session_store::config::{ConfigStore, ConsumptionMode, Settings};
use session_store::estimate_context_tokens;
use session_store::paths::{resolve_session_path, AgentPaths};
use session_store::session::{list_sessions, EntryBody, SessionFile};
use session_store::skills::{extract_vars, load_templates, render, SkillRegistry};
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::compaction;
use crate::error::RuntimeError;
use crate::event_bus::EventBus;
use crate::hooks::{HooksShared, RuntimeHooks};
use crate::models::ModelsBackend;
use crate::options::RuntimeOptions;
use crate::slash;

/// Reply envelope handed back to the caller.
type Reply = crate::command_reply::CommandReply;

/// Shared, lazily-owned inner tokio runtime. The runtime is removed from the
/// holder and dropped on a dedicated thread on shutdown / drop so it never
/// gets dropped from inside another runtime's thread.
type RuntimeHolder = Arc<std::sync::Mutex<Option<tokio::runtime::Runtime>>>;

fn build_runtime() -> Result<tokio::runtime::Runtime, RuntimeError> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::Other(format!("tokio runtime: {e}")))
}

enum ActorMsg {
    Command {
        cmd: AgentCommand,
        reply: oneshot::Sender<Reply>,
    },
    ApplyProviderSetup {
        setup: crate::provider_setup::ProviderSetup,
        reply: oneshot::Sender<Reply>,
    },
    ReloadModels {
        reply: oneshot::Sender<Reply>,
    },
    Snapshot {
        reply: oneshot::Sender<SessionSnapshot>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

/// Internal mutable state owned exclusively by the actor task.
struct ActorState {
    paths: AgentPaths,
    models: ModelsBackend,
    session: Arc<Mutex<SessionFile>>,
    context: Arc<Mutex<AgentContext>>,
    queues: Arc<AgentQueues>,
    provider: String,
    model_id: String,
    thinking_level: ThinkingLevel,
    active_names: Arc<StdRwLock<Vec<String>>>,
    cwd: Arc<StdRwLock<String>>,
    run_state: Arc<StdRwLock<RunState>>,
    session_id: String,
    session_file_path: PathBuf,
    extension_host: Arc<ExtensionHost>,
    registry: Arc<ToolRegistry>,
    skill_registry: SkillRegistry,
    settings: Settings,
    config: ConfigStore,
    file_queue: Arc<FileMutationQueue>,
    shell: Arc<dyn ShellRunner>,
    prompt_parts: agent_core::prompt::SystemPromptParts,
    last_usage: Option<Usage>,
    total_input: u64,
    total_output: u64,
    current_cancel: Arc<Mutex<Option<CancellationToken>>>,
    running: Arc<AtomicBool>,
    bus: Arc<EventBus>,
    compaction_in_progress: Arc<AtomicBool>,
    /// Entry ids aligned to the current in-memory context messages (kept
    /// verbatim window), used to pin compaction boundaries.
    message_ids: Vec<String>,
    /// Messages already persisted by the explicit prompt path; the loop
    /// outcome replays its seed messages, so these are skipped on replay to
    /// avoid writing the same entry twice to the JSONL session file.
    prepersisted: Vec<AgentMessage>,
}

/// A clone-able handle to a running runtime.
///
/// Safe to hold and call from any thread. [`AgentSessionHandle::send_command_blocking`]
/// must not be invoked from a thread that belongs to the runtime's own
/// multi-thread runtime (that would deadlock).
#[derive(Clone)]
pub struct AgentSessionHandle {
    inner: Arc<HandleInner>,
}

struct HandleInner {
    runtime: RuntimeHolder,
    actor_tx: mpsc::Sender<ActorMsg>,
    bus: Arc<EventBus>,
    state: Arc<Mutex<ActorState>>,
    ui_attached: Arc<AtomicBool>,
}

impl AgentSessionHandle {
    /// Dispatch a command asynchronously.
    pub async fn send_command(&self, cmd: AgentCommand) -> Reply {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .actor_tx
            .send(ActorMsg::Command { cmd, reply: tx })
            .await
            .is_err()
        {
            return Reply::err("runtime_closed", "runtime is shutting down");
        }
        rx.await
            .unwrap_or_else(|_| Reply::err("runtime_closed", "actor dropped reply"))
    }

    /// Dispatch a command synchronously from a non-runtime thread (JNI safe).
    ///
    /// Must not be called from a thread belonging to this runtime.
    pub fn send_command_blocking(&self, cmd: AgentCommand) -> Reply {
        let guard = self.inner.runtime.lock().unwrap();
        match guard.as_ref() {
            Some(rt) => rt.block_on(self.send_command(cmd)),
            None => Reply::err("runtime_closed", "runtime is shutting down"),
        }
    }

    /// Subscribe to the event stream. The receiver starts after the current
    /// moment; use [`Self::snapshot`] to resynchronize via `last_event_seq`.
    pub fn subscribe_events(&self) -> broadcast::Receiver<AgentEvent> {
        self.inner.bus.subscribe()
    }

    /// Subscribe and return the receiver plus every past event with
    /// `seq > since`, for late-subscriber replay.
    pub fn events_since(&self, since: u64) -> (broadcast::Receiver<AgentEvent>, Vec<AgentEvent>) {
        let bus = &self.inner.bus;
        (bus.subscribe(), bus.history_since(since))
    }

    /// Read the full session snapshot.
    pub async fn snapshot(&self) -> SessionSnapshot {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .actor_tx
            .send(ActorMsg::Snapshot { reply: tx })
            .await
            .is_err()
        {
            return empty_snapshot();
        }
        rx.await.unwrap_or_else(|_| empty_snapshot())
    }

    /// Mark whether a UI client is attached (gates extension prompts).
    pub fn set_ui_attached(&self, attached: bool) {
        self.inner.ui_attached.store(attached, Ordering::Relaxed);
    }

    /// Persist the provider setup to auth/models/settings, reload the backend
    /// and swap the active model provider/model.
    pub async fn apply_provider_setup(&self, setup: crate::provider_setup::ProviderSetup) -> Reply {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .actor_tx
            .send(ActorMsg::ApplyProviderSetup { setup, reply: tx })
            .await
            .is_err()
        {
            return Reply::err("runtime_closed", "runtime is shutting down");
        }
        rx.await
            .unwrap_or_else(|_| Reply::err("runtime_closed", "actor dropped reply"))
    }

    /// Re-read the config files; rebuild the models backend when changed.
    pub async fn reload_models(&self) -> Reply {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .actor_tx
            .send(ActorMsg::ReloadModels { reply: tx })
            .await
            .is_err()
        {
            return Reply::err("runtime_closed", "runtime is shutting down");
        }
        rx.await
            .unwrap_or_else(|_| Reply::err("runtime_closed", "actor dropped reply"))
    }
}

/// Assembled runtime. Owns its own multi-thread tokio runtime; dropping it
/// stops the actor and any in-flight run.
pub struct AgentRuntime {
    inner: Arc<HandleInner>,
    runtime: RuntimeHolder,
}

impl AgentRuntime {
    /// Assemble a runtime from the supplied options.
    pub fn new(options: RuntimeOptions) -> Result<Arc<Self>, RuntimeError> {
        let runtime = build_runtime()?;
        let holder: RuntimeHolder = Arc::new(std::sync::Mutex::new(Some(runtime)));

        let bus = Arc::new(EventBus::new(String::new(), options.ui_attached));
        let ui_attached = bus.ui_attached.clone();

        // Assemble on a dedicated OS thread that drives the inner runtime.
        // Calling `block_on` directly here would panic if the caller already
        // runs inside another tokio runtime (e.g. the test harness).
        let assembled = {
            let holder_c = holder.clone();
            let bus_c = bus.clone();
            std::thread::spawn(move || {
                let guard = holder_c.lock().unwrap();
                guard
                    .as_ref()
                    .expect("runtime present")
                    .block_on(assemble(options, bus_c))
            })
            .join()
            .map_err(|e| RuntimeError::Other(format!("assemble thread: {e:?}")))?
        }?;
        let state = Arc::new(Mutex::new(assembled));

        let (actor_tx, actor_rx) = mpsc::channel(64);
        let actor = {
            let guard = holder.lock().unwrap();
            let rt = guard.as_ref().expect("runtime present");
            rt.spawn(actor_loop(state.clone(), actor_rx))
        };
        let _actor = actor;

        let inner = Arc::new(HandleInner {
            runtime: holder.clone(),
            actor_tx,
            bus: bus.clone(),
            state: state.clone(),
            ui_attached,
        });

        Ok(Arc::new(Self {
            inner,
            runtime: holder,
        }))
    }

    /// Clone the session handle.
    pub fn handle(&self) -> AgentSessionHandle {
        AgentSessionHandle {
            inner: self.inner.clone(),
        }
    }

    /// Gracefully stop the actor and dispose extensions.
    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .actor_tx
            .send(ActorMsg::Shutdown { reply: tx })
            .await
            .is_err()
        {
            return;
        }
        let _ = rx.await;
        if let Ok(state) = self.inner.state.try_lock() {
            state.extension_host.dispose().await;
        }
        drop_runtime_off_thread(&self.runtime);
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        drop_runtime_off_thread(&self.runtime);
    }
}

/// Remove the inner runtime from the holder and drop it on a dedicated OS
/// thread so it is never dropped from inside another runtime's thread.
fn drop_runtime_off_thread(holder: &RuntimeHolder) {
    if let Some(rt) = holder.lock().unwrap().take() {
        std::thread::spawn(move || drop(rt));
    }
}

async fn assemble(options: RuntimeOptions, bus: Arc<EventBus>) -> Result<ActorState, RuntimeError> {
    let config = ConfigStore::with_paths(options.paths.clone())?;
    let settings = config.settings().clone();
    let cwd = resolve_cwd(&settings.default_cwd, &options.default_cwd);
    let external_dir = options.external_dir();
    let initial_file = options.initial_session_file.clone();

    // Open or create the session file.
    let (session, session_id, session_file_path) = match initial_file {
        Some(path) => {
            let file = SessionFile::open(&path)?;
            let id = file.session_id().to_string();
            (Arc::new(Mutex::new(file)), id, path)
        }
        None => {
            let id = uuid::Uuid::new_v4().simple().to_string();
            let created_at = agent_protocol::now_ms();
            let path = resolve_session_path(&options.paths.sessions_dir(), &cwd, &id, created_at);
            let file = SessionFile::create_new(&path, cwd.clone(), id.clone())?;
            (Arc::new(Mutex::new(file)), id, path)
        }
    };

    let (view, persisted) = {
        let guard = session.lock().await;
        let leaf = guard.leaf_id().to_string();
        let view = guard.build_context(&leaf)?;
        let state = guard.state_at(&leaf)?;
        (view, state)
    };

    let list = options.models.resolver.list_models();
    let fallback = list.first().cloned();
    let provider = persisted
        .provider
        .clone()
        .or_else(|| settings.default_provider.clone())
        .or_else(|| fallback.as_ref().map(|m| m.provider.clone()))
        .unwrap_or_else(|| "mock".to_string());
    let model_id = persisted
        .model_id
        .clone()
        .or_else(|| settings.default_model.clone())
        .or_else(|| fallback.as_ref().map(|m| m.model_id.clone()))
        .unwrap_or_else(|| "mock-model".to_string());

    let mut registry = ToolRegistry::new();
    for tool in agent_core::tools::core_tools() {
        registry
            .register(tool)
            .map_err(|e| RuntimeError::Other(e.to_string()))?;
    }

    let bundled_dirs: Vec<PathBuf> = options.bundled_skills_dir.clone().into_iter().collect();
    let mut skill_registry = SkillRegistry::new(
        options.paths.skills_dir(),
        bundled_dirs,
        options.extra_skill_dirs.clone(),
    );
    skill_registry.discover()?;

    let bridges = options.bridges;
    let active_names: Arc<StdRwLock<Vec<String>>> = Arc::new(StdRwLock::new(Vec::new()));
    let session_sink = session.clone();
    let active_names_sink = active_names.clone();
    let prompts_dir = options.paths.prompts_dir();
    let ui_attached = bus.ui_attached.clone();

    let services = HostServices {
        shell: bridges.shell.clone(),
        file_queue: Arc::new(FileMutationQueue::new()),
        events: bus.clone() as Arc<dyn EventSink>,
        custom_message_sink: Arc::new(move |msg: AgentMessage| {
            let Ok(mut guard) = session_sink.try_lock() else {
                return;
            };
            match &msg {
                AgentMessage::Custom {
                    custom_type,
                    content,
                    display,
                    details,
                    ..
                } => {
                    let _ = guard.append_custom_message(
                        custom_type.clone(),
                        content.clone(),
                        *display,
                        details.clone(),
                    );
                }
                other => {
                    let _ = guard.append_message(other.clone());
                }
            }
        }),
        on_active_tools_changed: Arc::new(move |names: &[String]| {
            *active_names_sink.write().unwrap() = names.to_vec();
        }),
        prompt_template_resolver: Arc::new(move |name: &str, args: &str| {
            let templates = load_templates(&prompts_dir);
            let tpl = templates.iter().find(|t| t.name == name)?;
            let mut vars: BTreeMap<String, String> = BTreeMap::new();
            if !args.trim().is_empty() {
                for var in extract_vars(&tpl.raw) {
                    vars.insert(var, args.trim().to_string());
                }
            }
            Some(render(&tpl.raw, &vars))
        }),
        ui_prompts: Arc::new(UiPromptRegistry::new()),
        ui_attached: ui_attached.clone(),
    };

    let external_config = ExternalConfig {
        root_dir: external_dir.clone(),
        env: BTreeMap::new(),
        python_bin: None,
    };

    let registry_arc = Arc::new(registry);
    let mut host = ExtensionHost::new(services, Arc::clone(&registry_arc), external_config);
    let enabled: BTreeSet<&str> = settings
        .enabled_extensions
        .iter()
        .map(|s| s.as_str())
        .collect();
    if enabled.contains("terminal") {
        host.register_extension(ext_terminal::extension(bridges.terminal.clone()));
    }
    if enabled.contains("browser") {
        host.register_extension(ext_browser::extension(bridges.browser.clone()));
    }
    if enabled.contains("files-ui") {
        host.register_extension(ext_files_ui::extension(bridges.files_ui.clone()));
    }
    // `init_all_arc` takes ownership of the unique registry `Arc`, runs every
    // extension/extension-external registration, seeds the active tool set and
    // repackages the registry so the host's weak view stays valid.
    let registry_arc = host
        .init_all_arc(registry_arc)
        .await
        .map_err(|e| RuntimeError::Extension(e.to_string()))?;
    let host = Arc::new(host);

    // The host already seeded its active set from registry defaults after
    // `init_all`; restore the persisted active set when present.
    if !persisted.active_tools.is_empty() {
        host.active_tools()
            .set_active(&persisted.active_tools)
            .await;
    }
    let active = host.active_tools().active_names();
    *active_names.write().unwrap() = active;

    let extension_hint = settings.extension_hint_in_prompt.then(|| {
        "可扩展工具域（用 tool_search 搜索并激活）：terminal · browser · files_ui".to_string()
    });
    let skills_index = (!skill_registry.is_empty()).then(|| skill_registry.index_text());
    let prompt_parts = default_prompt_parts(extension_hint, skills_index);

    let tools = resolve_active_tools(&registry_arc, &active_names.read().unwrap().clone());
    let context = AgentContext {
        system_prompt: prompt_parts.base_instructions.clone(),
        messages: view.messages,
        tools,
    };

    let steering_mode = match settings.steering_mode {
        ConsumptionMode::OneAtATime => QueueMode::OneAtATime,
        ConsumptionMode::All => QueueMode::All,
    };
    let follow_up_mode = match settings.follow_up_mode {
        ConsumptionMode::OneAtATime => QueueMode::OneAtATime,
        ConsumptionMode::All => QueueMode::All,
    };

    let message_ids = aligned_message_ids(&*session.lock().await, &context.messages);

    Ok(ActorState {
        paths: options.paths.clone(),
        models: options.models,
        session,
        context: Arc::new(Mutex::new(context)),
        queues: Arc::new(AgentQueues::new(steering_mode, follow_up_mode)),
        provider,
        model_id,
        thinking_level: persisted.thinking_level,
        active_names,
        cwd: Arc::new(StdRwLock::new(cwd)),
        run_state: Arc::new(StdRwLock::new(RunState::Idle)),
        session_id,
        session_file_path,
        extension_host: host,
        registry: registry_arc,
        skill_registry,
        settings,
        config,
        file_queue: Arc::new(FileMutationQueue::new()),
        shell: bridges.shell,
        prompt_parts,
        last_usage: None,
        total_input: 0,
        total_output: 0,
        current_cancel: Arc::new(Mutex::new(None)),
        running: Arc::new(AtomicBool::new(false)),
        bus,
        compaction_in_progress: Arc::new(AtomicBool::new(false)),
        message_ids,
        prepersisted: Vec::new(),
    })
}

/// Build entry ids aligned to the kept verbatim messages on the current leaf.
fn aligned_message_ids(session: &SessionFile, messages: &[AgentMessage]) -> Vec<String> {
    let leaf = session.leaf_id().to_string();
    let chain = session.chain_from(&leaf).unwrap_or_default();
    let mut ids: Vec<String> = Vec::new();
    for entry in chain {
        let is_msg = matches!(
            entry.body,
            EntryBody::Message { .. } | EntryBody::CustomMessage { .. }
        );
        if is_msg {
            ids.push(entry.id.clone());
        }
    }
    // The synthesized compaction summary System message is not a stored entry.
    let messages_len = messages.len();
    if ids.len() > messages_len {
        ids.drain(..ids.len() - messages_len);
    }
    ids
}

async fn actor_loop(state: Arc<Mutex<ActorState>>, mut rx: mpsc::Receiver<ActorMsg>) {
    while let Some(msg) = rx.recv().await {
        match msg {
            ActorMsg::Command { cmd, reply } => {
                let outcome = dispatch(&state, cmd).await;
                let _ = reply.send(outcome);
            }
            ActorMsg::ApplyProviderSetup { setup, reply } => {
                let outcome = match apply_provider_setup(&state, setup).await {
                    Ok(r) => r,
                    Err(e) => Reply::err(e.code(), e.to_string()),
                };
                let _ = reply.send(outcome);
            }
            ActorMsg::ReloadModels { reply } => {
                let outcome = match reload_models(&state).await {
                    Ok(r) => r,
                    Err(e) => Reply::err(e.code(), e.to_string()),
                };
                let _ = reply.send(outcome);
            }
            ActorMsg::Snapshot { reply } => {
                let snap = build_snapshot(&state).await;
                let _ = reply.send(snap);
            }
            ActorMsg::Shutdown { reply } => {
                let _ = reply.send(());
                break;
            }
        }
    }
}

async fn dispatch(state: &Arc<Mutex<ActorState>>, cmd: AgentCommand) -> Reply {
    let mut guard = state.lock().await;
    match dispatch_inner(state, &mut guard, cmd).await {
        Ok(reply) => reply,
        Err(e) => Reply::err(e.code(), e.to_string()),
    }
}

async fn dispatch_inner(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    cmd: AgentCommand,
) -> Result<Reply, RuntimeError> {
    match cmd {
        AgentCommand::Prompt { text, images, cwd } => {
            start_prompt(state, s, text, images, cwd).await
        }
        AgentCommand::Steer { text, images } => steer(state, s, text, images).await,
        AgentCommand::FollowUp { text } => follow_up(state, s, text).await,
        AgentCommand::RemoveQueuedMessage { queue_kind, index } => {
            remove_queued(s, queue_kind, index)
        }
        AgentCommand::Abort => abort(s).await,
        AgentCommand::RetryContinue => retry_continue(state, s).await,
        AgentCommand::Compact {
            custom_instructions,
        } => manual_compact(s, custom_instructions).await,
        AgentCommand::SetModel { provider, model_id } => set_model(s, provider, model_id).await,
        AgentCommand::SetThinkingLevel { level } => set_thinking(s, level),
        AgentCommand::SetActiveTools { names } => set_active_tools(s, names).await,
        AgentCommand::ListRegisteredTools => list_tools(s),
        AgentCommand::NewSession { cwd } => new_session(state, s, cwd).await,
        AgentCommand::ListSessions { limit, offset } => list_sessions_cmd(s, limit, offset),
        AgentCommand::ResumeSession { session_file_path } => {
            resume_session(s, session_file_path).await
        }
        AgentCommand::NavigateTree {
            target_id,
            summarize,
        } => navigate_tree(s, target_id, summarize).await,
        AgentCommand::ForkSession { from_id } => fork_session(s, from_id).await,
        AgentCommand::SetSessionLabel { id, label } => set_label(s, id, label),
        AgentCommand::SetSessionName { name } => set_session_name(s, name),
        AgentCommand::GetSnapshot => Ok(Reply::ok(
            serde_json::to_value(build_snapshot_from_state(s)).unwrap_or_default(),
        )),
        AgentCommand::RespondUiPrompt { prompt_id, value } => {
            s.extension_host.respond_ui_prompt(&prompt_id, value);
            Ok(Reply::ok_empty())
        }
        AgentCommand::ExecuteSlashCommand { raw_input } => slash_command(state, s, raw_input).await,
        AgentCommand::SetCwd { path } => set_cwd(s, path),
    }
}

// ---- prompt / run ----

fn user_message(text: String, images: Vec<ImageAttachment>) -> AgentMessage {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(agent_protocol::UserContent::text(text));
    }
    for img in images {
        content.push(img.into());
    }
    AgentMessage::User {
        content,
        timestamp: agent_protocol::now_ms(),
    }
}

#[allow(clippy::redundant_closure)]
async fn start_prompt(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    text: String,
    images: Vec<ImageAttachment>,
    cwd: Option<String>,
) -> Result<Reply, RuntimeError> {
    if s.running.load(Ordering::Relaxed) {
        return Ok(Reply::err_hint(
            "busy",
            "agent is already running",
            "use Steer to inject a correction mid-run",
        ));
    }
    if let Some(dir) = cwd {
        apply_cwd(s, dir)?;
    }

    // Pick up external edits to settings.json / models.json / auth.json before
    // starting a turn (design 11.2): no restart required after a vim edit.
    let changed = s
        .config
        .reload_if_changed()
        .map_err(|e| RuntimeError::Store(e))?;
    if changed {
        rebuild_backend(s)?;
    }

    if s.models.resolver.list_models().is_empty() {
        return Ok(Reply::err_hint(
            "model_config",
            "尚未配置可用模型或 API Key",
            "请在首屏设置卡片填写 provider、base_url、模型与 API Key，或编辑 $HOME/.pi-agent/auth.json",
        ));
    }
    if let Err(e) = s.models.resolver.resolve(&s.provider, &s.model_id).await {
        return Ok(Reply::err_hint(
            "model_config",
            format!("当前模型不可用：{}", e.message),
            "请在首屏设置卡片或 $HOME/.pi-agent/models.json 中检查 provider 与模型配置",
        ));
    }

    let msg = user_message(text, images);
    persist_message(s, msg.clone())?;
    spawn_run(state, s, vec![msg], false).await;
    Ok(Reply::ok_empty())
}

async fn steer(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    text: String,
    images: Vec<ImageAttachment>,
) -> Result<Reply, RuntimeError> {
    if s.running.load(Ordering::Relaxed) {
        let msg = user_message(text, images);
        s.queues.push_steering(msg);
        emit_queue_changed(s);
        Ok(Reply::ok_empty())
    } else {
        start_prompt(state, s, text, images, None).await
    }
}

async fn follow_up(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    text: String,
) -> Result<Reply, RuntimeError> {
    if s.running.load(Ordering::Relaxed) {
        s.queues.push_follow_up(AgentMessage::user_text(text));
        emit_queue_changed(s);
        Ok(Reply::ok_empty())
    } else {
        start_prompt(state, s, text, Vec::new(), None).await
    }
}

fn remove_queued(s: &mut ActorState, kind: QueueKind, index: usize) -> Result<Reply, RuntimeError> {
    let removed = match kind {
        QueueKind::Steer => s.queues.remove_steering(index),
        QueueKind::FollowUp => s.queues.remove_follow_up(index),
    };
    match removed {
        Some(_) => {
            emit_queue_changed(s);
            Ok(Reply::ok_empty())
        }
        None => Ok(Reply::err(
            "index_out_of_range",
            "queued message index does not exist",
        )),
    }
}

async fn abort(s: &mut ActorState) -> Result<Reply, RuntimeError> {
    if let Some(token) = s.current_cancel.lock().await.as_ref() {
        token.cancel();
    }
    Ok(Reply::ok_empty())
}

async fn retry_continue(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
) -> Result<Reply, RuntimeError> {
    if s.running.load(Ordering::Relaxed) {
        return Ok(Reply::err("busy", "agent is already running"));
    }
    if s.context.lock().await.messages.is_empty() {
        return Ok(Reply::err(
            "invalid_state",
            "context is empty, nothing to continue",
        ));
    }
    spawn_run(state, s, Vec::new(), true).await;
    Ok(Reply::ok_empty())
}

async fn spawn_run(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    prompts: Vec<AgentMessage>,
    continue_run: bool,
) {
    let cancel = CancellationToken::new();
    *s.current_cancel.lock().await = Some(cancel.clone());
    s.running.store(true, Ordering::Relaxed);
    *s.run_state.write().unwrap() = RunState::Streaming;

    let context = s.context.clone();
    let hooks = build_hooks(s);
    let config = build_config(s, hooks);

    let state_ref = state.clone();
    tokio::spawn(async move {
        // Hold only the context guard for the loop; the ActorState lock stays
        // free so mid-run Steer / FollowUp / remove-queue commands can be
        // dispatched without blocking on the in-flight run.
        let mut ctx = context.lock().await;
        let outcome = if continue_run {
            run_agent_loop_continue(&mut ctx, &config, cancel).await
        } else {
            run_agent_loop(&mut ctx, prompts, &config, cancel).await
        };
        drop(ctx);
        let mut owned = state_ref.lock().await;
        finalize_run(&mut owned, outcome).await;
    });
}

fn build_hooks(s: &ActorState) -> Arc<RuntimeHooks> {
    let shared = HooksShared {
        host: s.extension_host.clone(),
        models: s.models.clone(),
        session: s.session.clone(),
        settings: s.settings.clone(),
        bus: s.bus.clone(),
        run_state: s.run_state.clone(),
        compaction_in_progress: s.compaction_in_progress.clone(),
    };
    Arc::new(RuntimeHooks::new(shared))
}

fn build_config(s: &ActorState, hooks: Arc<RuntimeHooks>) -> AgentLoopConfig {
    let bash = BashSettings {
        command_prefix: s.settings.bash_command_prefix.clone(),
        extra_env: s.settings.bash_extra_env.clone(),
        expose_session_env: s.settings.expose_session_env,
        session_env: BTreeMap::new(),
        shell_path: None,
        temp_dir: None,
        home: None,
    };
    AgentLoopConfig {
        model_client: s.models.client.clone(),
        model_resolver: s.models.resolver.clone(),
        provider: s.provider.clone(),
        model_id: s.model_id.clone(),
        thinking_level: s.thinking_level,
        session_id: s.session_id.clone(),
        cwd: s.cwd.clone(),
        max_tokens: None,
        shell: s.shell.clone(),
        file_queue: s.file_queue.clone(),
        bash,
        queues: s.queues.clone(),
        events: s.bus.clone() as Arc<dyn EventSink>,
        hooks,
        prompt_parts: s.prompt_parts.clone(),
    }
}

async fn finalize_run(owned: &mut ActorState, outcome: AgentLoopOutcome) {
    let mut last_usage: Option<Usage> = None;
    for msg in &outcome.new_messages {
        if matches!(msg, AgentMessage::System { .. }) {
            continue;
        }
        if let AgentMessage::Assistant { usage, .. } = msg {
            last_usage = *usage;
        }
        // The explicit prompt path already persisted seed messages; skip the
        // replay copy so the JSONL file never duplicates an entry.
        if let Some(pos) = owned.prepersisted.iter().position(|p| p == msg) {
            owned.prepersisted.remove(pos);
            continue;
        }
        let mut session = owned.session.lock().await;
        let _ = session.append_message(msg.clone());
    }
    if let Some(usage) = last_usage {
        owned.last_usage = Some(usage);
        owned.total_input = owned.total_input.saturating_add(usage.input_tokens);
        owned.total_output = owned.total_output.saturating_add(usage.output_tokens);
    }
    *owned.run_state.write().unwrap() = RunState::Idle;
    owned.running.store(false, Ordering::Relaxed);
    *owned.current_cancel.lock().await = None;
}

// ---- settings changes ----

async fn set_model(
    s: &mut ActorState,
    provider: String,
    model_id: String,
) -> Result<Reply, RuntimeError> {
    s.models
        .resolver
        .resolve(&provider, &model_id)
        .await
        .map_err(|e| RuntimeError::ModelConfig(e.message))?;
    s.provider = provider.clone();
    s.model_id = model_id.clone();
    if let Ok(mut session) = s.session.try_lock() {
        let _ = session.append_model_change(provider.clone(), model_id.clone());
    }
    s.bus
        .emit_payload(AgentEventPayload::ModelChanged { provider, model_id });
    Ok(Reply::ok_empty())
}

/// Rebuild the models backend from the cached [`ConfigStore`] and sync the
/// active provider/model with the settings defaults.
fn rebuild_backend(s: &mut ActorState) -> Result<(), RuntimeError> {
    let backend = crate::models::registry_from_config(&s.config)?;
    if let Some(provider) = s.config.settings().default_provider.clone() {
        if !provider.is_empty() {
            s.provider = provider;
        }
    }
    if let Some(model) = s.config.settings().default_model.clone() {
        if !model.is_empty() {
            s.model_id = model;
        }
    }
    s.models = backend;
    s.settings = s.config.settings().clone();
    Ok(())
}

/// Reload config files from disk; rebuild the backend when anything changed.
#[allow(clippy::redundant_closure)]
async fn reload_models(state: &Arc<Mutex<ActorState>>) -> Result<Reply, RuntimeError> {
    let mut s = state.lock().await;
    let changed = s
        .config
        .reload_if_changed()
        .map_err(|e| RuntimeError::Store(e))?;
    if changed {
        rebuild_backend(&mut s)?;
    }
    let models: Vec<String> = s
        .models
        .resolver
        .list_models()
        .into_iter()
        .map(|m| format!("{}/{}", m.provider, m.model_id))
        .collect();
    Ok(Reply::ok(serde_json::json!({
        "models": models,
        "defaultProvider": s.provider,
        "defaultModel": s.model_id,
    })))
}

/// Persist the provider setup and swap the active backend.
async fn apply_provider_setup(
    state: &Arc<Mutex<ActorState>>,
    setup: crate::provider_setup::ProviderSetup,
) -> Result<Reply, RuntimeError> {
    let mut s = state.lock().await;
    crate::provider_setup::persist_provider_setup(&s.paths, &setup)?;
    s.config = ConfigStore::load_from(s.paths.root())?;
    rebuild_backend(&mut s)?;
    s.bus.emit_payload(AgentEventPayload::ModelChanged {
        provider: s.provider.clone(),
        model_id: s.model_id.clone(),
    });
    Ok(Reply::ok(serde_json::json!({
        "provider": s.provider,
        "modelId": s.model_id,
    })))
}

fn set_thinking(s: &mut ActorState, level: ThinkingLevel) -> Result<Reply, RuntimeError> {
    s.thinking_level = level;
    if let Ok(mut session) = s.session.try_lock() {
        let _ = session.append_thinking_level_change(level);
    }
    s.bus
        .emit_payload(AgentEventPayload::ThinkingLevelChanged { level });
    Ok(Reply::ok_empty())
}

async fn set_active_tools(s: &mut ActorState, names: Vec<String>) -> Result<Reply, RuntimeError> {
    let active = s.extension_host.active_tools().set_active(&names).await;
    *s.active_names.write().unwrap() = active.clone();
    if let Ok(mut session) = s.session.try_lock() {
        let _ = session.append_active_tools_change(active.clone());
    }
    s.bus.emit_payload(AgentEventPayload::ActiveToolsChanged {
        active_tools: active,
    });
    Ok(Reply::ok_empty())
}

fn empty_snapshot() -> SessionSnapshot {
    SessionSnapshot {
        session_id: String::new(),
        session_name: None,
        session_file_path: None,
        cwd: String::new(),
        leaf_id: String::new(),
        branch_options: Vec::new(),
        provider: String::new(),
        model_id: String::new(),
        thinking_level: ThinkingLevel::Off,
        active_tool_names: Vec::new(),
        registered_tool_count: 0,
        run_state: RunState::Idle,
        messages: Vec::new(),
        steering_queue: Vec::new(),
        follow_up_queue: Vec::new(),
        usage: UsageSummary::default(),
        extension_statuses: BTreeMap::new(),
        last_event_seq: 0,
    }
}

fn list_tools(s: &ActorState) -> Result<Reply, RuntimeError> {
    let active = s.active_names.read().unwrap().clone();
    let mut tools = Vec::new();
    for decl in s.registry.declarations() {
        let is_active = active.contains(&decl.name);
        // Shape matches the protocol `RegisteredToolInfo` DTO: the per-tool
        // source is already carried inside `declaration.source`.
        tools.push(serde_json::json!({
            "declaration": decl,
            "isActive": is_active,
        }));
    }
    Ok(Reply::ok(serde_json::json!({ "tools": tools })))
}

// ---- session lifecycle ----

async fn new_session(
    _state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    cwd: Option<String>,
) -> Result<Reply, RuntimeError> {
    if let Some(dir) = cwd {
        apply_cwd(s, dir)?;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let created_at = agent_protocol::now_ms();
    let path = resolve_session_path(
        &s.paths.sessions_dir(),
        &s.cwd.read().unwrap(),
        &id,
        created_at,
    );
    let file = SessionFile::create_new(&path, s.cwd.read().unwrap().clone(), id.clone())?;
    *s.session.lock().await = file;
    s.context.lock().await.messages = Vec::new();
    s.message_ids = Vec::new();
    s.prepersisted = Vec::new();
    s.session_id = id.clone();
    s.session_file_path = path.clone();
    s.bus.set_session_id(id.clone());
    s.bus.emit_payload(AgentEventPayload::SessionChanged {
        session_id: id.clone(),
        session_file_path: Some(path.to_string_lossy().to_string()),
        name: None,
    });
    Ok(Reply::ok(serde_json::json!({
        "sessionId": id,
        "sessionFilePath": path.to_string_lossy().to_string(),
    })))
}

fn list_sessions_cmd(
    s: &ActorState,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Reply, RuntimeError> {
    let limit = limit.unwrap_or(50);
    let offset = offset.unwrap_or(0);
    let (entries, total) = list_sessions(&s.paths.sessions_dir(), limit, offset);
    Ok(Reply::ok(serde_json::json!({
        "sessions": entries,
        "total": total,
    })))
}

async fn resume_session(
    s: &mut ActorState,
    session_file_path: String,
) -> Result<Reply, RuntimeError> {
    let file = SessionFile::open(Path::new(&session_file_path))
        .map_err(|_| RuntimeError::NotFound(session_file_path.clone()))?;
    let id = file.session_id().to_string();
    let leaf = file.leaf_id().to_string();
    let view = file.build_context(&leaf)?;
    let state = file.state_at(&leaf)?;
    let message_ids = aligned_message_ids(&file, &view.messages);
    *s.session.lock().await = file;
    s.context.lock().await.messages = view.messages;
    s.message_ids = message_ids;
    s.session_id = id.clone();
    s.session_file_path = PathBuf::from(&session_file_path);
    s.provider = state.provider.unwrap_or_else(|| s.provider.clone());
    s.model_id = state.model_id.unwrap_or_else(|| s.model_id.clone());
    s.thinking_level = state.thinking_level;
    s.bus.set_session_id(id.clone());
    s.bus.emit_payload(AgentEventPayload::SessionChanged {
        session_id: id.clone(),
        session_file_path: Some(session_file_path.clone()),
        name: None,
    });
    Ok(Reply::ok(serde_json::json!({
        "sessionId": id,
        "sessionFilePath": session_file_path,
        "leafId": leaf,
    })))
}

async fn navigate_tree(
    s: &mut ActorState,
    target_id: String,
    _summarize: bool,
) -> Result<Reply, RuntimeError> {
    let mut file = s.session.lock().await;
    file.navigate_tree(&target_id)?;
    let leaf = file.leaf_id().to_string();
    let view = file.build_context(&leaf)?;
    s.message_ids = aligned_message_ids(&file, &view.messages);
    s.context.lock().await.messages = view.messages;
    drop(file);
    emit_tree_changed(s);
    Ok(Reply::ok_empty())
}

async fn fork_session(s: &mut ActorState, from_id: Option<String>) -> Result<Reply, RuntimeError> {
    let file = s.session.lock().await;
    let from = from_id.unwrap_or_else(|| file.leaf_id().to_string());
    let id = uuid::Uuid::new_v4().simple().to_string();
    let created_at = agent_protocol::now_ms();
    let path = resolve_session_path(
        &s.paths.sessions_dir(),
        &s.cwd.read().unwrap(),
        &id,
        created_at,
    );
    let fork = file.fork_to_file(&from, &path)?;
    let fork_id = fork.session_id().to_string();
    let view = fork.build_context(fork.leaf_id())?;
    let message_ids = aligned_message_ids(&fork, &view.messages);
    drop(file);
    *s.session.lock().await = fork;
    s.context.lock().await.messages = view.messages;
    s.message_ids = message_ids;
    s.session_id = fork_id.clone();
    s.session_file_path = path.clone();
    s.bus.set_session_id(fork_id.clone());
    Ok(Reply::ok(serde_json::json!({
        "sessionId": fork_id,
        "sessionFilePath": path.to_string_lossy().to_string(),
    })))
}

fn set_label(s: &mut ActorState, id: String, label: String) -> Result<Reply, RuntimeError> {
    if let Ok(mut session) = s.session.try_lock() {
        session.add_label(id, label)?;
    }
    Ok(Reply::ok_empty())
}

fn set_session_name(s: &mut ActorState, name: String) -> Result<Reply, RuntimeError> {
    if let Ok(mut session) = s.session.try_lock() {
        session.set_session_name(Some(name))?;
    }
    Ok(Reply::ok_empty())
}

fn set_cwd(s: &mut ActorState, path: String) -> Result<Reply, RuntimeError> {
    apply_cwd(s, path)?;
    Ok(Reply::ok_empty())
}

fn apply_cwd(s: &mut ActorState, dir: String) -> Result<(), RuntimeError> {
    let p = Path::new(&dir);
    if !p.is_dir() {
        return Err(RuntimeError::NotFound(format!("not a directory: {dir}")));
    }
    *s.cwd.write().unwrap() = dir;
    Ok(())
}

fn resolve_cwd(default_setting: &str, options_default: &Path) -> String {
    let candidate = if default_setting.is_empty() || default_setting == "$HOME" {
        options_default.to_path_buf()
    } else {
        PathBuf::from(default_setting)
    };
    candidate.to_string_lossy().to_string()
}

// ---- slash ----

async fn slash_command(
    state: &Arc<Mutex<ActorState>>,
    s: &mut ActorState,
    raw_input: String,
) -> Result<Reply, RuntimeError> {
    let outcome = slash::resolve(&raw_input);
    match outcome {
        slash::SlashOutcome::NewSession => Box::pin(new_session(state, s, None)).await,
        slash::SlashOutcome::Compact { instructions } => {
            Box::pin(manual_compact(s, instructions)).await
        }
        slash::SlashOutcome::OpenPanel { ui_action } => Ok(Reply::ok(serde_json::json!({
            "uiAction": ui_action,
        }))),
        slash::SlashOutcome::Skill { name } => {
            let body = s
                .skill_registry
                .read_content(&name)
                .ok_or_else(|| RuntimeError::NotFound(format!("skill `{name}` not found")))?;
            let msg = slash::skill_prompt_body(&name, &body);
            persist_message(s, msg.clone())?;
            spawn_run(state, s, vec![msg], false).await;
            Ok(Reply::ok(serde_json::json!({"treatedAsPrompt": true})))
        }
        slash::SlashOutcome::Defer => match s.extension_host.handle_input(&raw_input).await {
            InputResolution::HandledLocally => Ok(Reply::ok_empty()),
            InputResolution::Prompt(text) => {
                let msg = AgentMessage::user_text(text);
                persist_message(s, msg.clone())?;
                spawn_run(state, s, vec![msg], false).await;
                Ok(Reply::ok(serde_json::json!({"treatedAsPrompt": true})))
            }
            InputResolution::Unchanged => {
                let msg = AgentMessage::user_text(raw_input);
                persist_message(s, msg.clone())?;
                spawn_run(state, s, vec![msg], false).await;
                Ok(Reply::ok(serde_json::json!({"treatedAsPrompt": true})))
            }
        },
        slash::SlashOutcome::Prompt { text } => {
            let msg = AgentMessage::user_text(text);
            persist_message(s, msg.clone())?;
            spawn_run(state, s, vec![msg], false).await;
            Ok(Reply::ok(serde_json::json!({"treatedAsPrompt": true})))
        }
    }
}

// ---- compaction ----

async fn manual_compact(
    s: &mut ActorState,
    instructions: Option<String>,
) -> Result<Reply, RuntimeError> {
    if s.running.load(Ordering::Relaxed) {
        return Ok(Reply::err("busy", "agent is running; compaction deferred"));
    }
    *s.run_state.write().unwrap() = RunState::Compacting;
    s.bus.emit_payload(AgentEventPayload::CompactionStart {
        reason: agent_protocol::CompactionReason::Manual,
    });

    let keep_recent = s.settings.keep_recent_tokens_on_compact;
    let outcome = {
        let ctx = s.context.lock().await;
        compaction::summarize(
            &s.models.client,
            &s.models.resolver,
            &s.provider,
            &s.model_id,
            &ctx.messages,
            keep_recent,
            instructions.as_deref(),
            &CancellationToken::new(),
        )
        .await
    };

    match outcome {
        Ok(outcome) => {
            let mut ctx = s.context.lock().await;
            if outcome.keep_from_index < ctx.messages.len() {
                let kept: Vec<AgentMessage> = ctx.messages[outcome.keep_from_index..].to_vec();
                let first_kept_id = s
                    .message_ids
                    .get(outcome.keep_from_index)
                    .cloned()
                    .unwrap_or_default();
                let summary_msg = AgentMessage::System {
                    content: format!("[上下文压缩摘要]\n\n{}", outcome.summary),
                    tools_added: Vec::new(),
                    tools_removed: Vec::new(),
                    timestamp: agent_protocol::now_ms(),
                };
                ctx.messages = std::iter::once(summary_msg).chain(kept).collect();
                drop(ctx);
                if let Ok(mut session) = s.session.try_lock() {
                    let _ = session.append_compaction(
                        outcome.summary.clone(),
                        first_kept_id,
                        outcome.tokens_before,
                    );
                }
            }
            s.bus.emit_payload(AgentEventPayload::CompactionEnd {
                summary: Some(outcome.summary),
                tokens_before: Some(outcome.tokens_before),
                tokens_after: Some(outcome.tokens_after),
                error: None,
            });
        }
        Err(e) => {
            s.bus.emit_payload(AgentEventPayload::CompactionEnd {
                summary: None,
                tokens_before: None,
                tokens_after: None,
                error: Some(e.message),
            });
        }
    }
    *s.run_state.write().unwrap() = RunState::Idle;
    Ok(Reply::ok_empty())
}

// ---- snapshot ----

async fn build_snapshot(state: &Arc<Mutex<ActorState>>) -> SessionSnapshot {
    let guard = state.lock().await;
    build_snapshot_from_state(&guard)
}

fn build_snapshot_from_state(s: &ActorState) -> SessionSnapshot {
    let messages = s
        .session
        .try_lock()
        .map(|file| file.build_ui_messages(file.leaf_id()).unwrap_or_default())
        .unwrap_or_default();
    let steering = s.queues.preview_steering_text();
    let follow_up = s.queues.preview_follow_up_text();
    let registered = s.registry.len();
    let active = s.active_names.read().unwrap().clone();
    let context_tokens = s
        .context
        .try_lock()
        .map(|g| estimate_context_tokens(&g.messages))
        .unwrap_or(0);
    let context_window = s
        .models
        .resolver
        .list_models()
        .into_iter()
        .find(|m| m.provider == s.provider && m.model_id == s.model_id)
        .map(|m| m.context_window)
        .unwrap_or(0);
    let ratio = if context_window == 0 {
        0.0
    } else {
        (context_tokens as f32 / context_window as f32).clamp(0.0, 1.0)
    };

    let session_name = s.session.try_lock().ok().and_then(|f| f.session_name());
    let leaf_id = s
        .session
        .try_lock()
        .map(|f| f.leaf_id().to_string())
        .unwrap_or_default();

    SessionSnapshot {
        session_id: s.session_id.clone(),
        session_name,
        session_file_path: Some(s.session_file_path.to_string_lossy().to_string()),
        cwd: s.cwd.read().unwrap().clone(),
        leaf_id,
        branch_options: Vec::new(),
        provider: s.provider.clone(),
        model_id: s.model_id.clone(),
        thinking_level: s.thinking_level,
        active_tool_names: active,
        registered_tool_count: registered,
        run_state: *s.run_state.read().unwrap(),
        messages,
        steering_queue: steering,
        follow_up_queue: follow_up,
        usage: UsageSummary {
            last_usage: s.last_usage,
            context_tokens,
            context_window,
            context_ratio: ratio,
            total_input_tokens: s.total_input,
            total_output_tokens: s.total_output,
        },
        extension_statuses: s.bus.extension_statuses(),
        last_event_seq: s.bus.last_seq(),
    }
}

fn emit_queue_changed(s: &ActorState) {
    s.bus.emit_payload(AgentEventPayload::QueueChanged {
        steering: s.queues.preview_steering_text(),
        follow_up: s.queues.preview_follow_up_text(),
    });
}

fn emit_tree_changed(s: &ActorState) {
    s.bus.emit_payload(AgentEventPayload::TreeChanged {
        leaf_id: s
            .session
            .try_lock()
            .map(|f| f.leaf_id().to_string())
            .unwrap_or_default(),
        branches: Vec::new(),
    });
}

fn persist_message(s: &mut ActorState, msg: AgentMessage) -> Result<(), RuntimeError> {
    let mut session = s
        .session
        .try_lock()
        .map_err(|e| RuntimeError::Other(format!("session lock: {e}")))?;
    let entry = session.append_message(msg.clone())?;
    s.message_ids.push(entry.id);
    s.prepersisted.push(msg);
    Ok(())
}
