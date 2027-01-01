//! Agent run context, loop configuration and shared run state.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use tokio_util::sync::CancellationToken;

use agent_protocol::{AgentMessage, ThinkingLevel, ToolDeclaration};

use crate::file_queue::FileMutationQueue;
use crate::hooks::{AgentLoopHooks, EventSink, MessageQueues};
use crate::model::{ModelClient, ModelResolver, ResolvedModel};
use crate::prompt::SystemPromptParts;
use crate::tools::{BashSettings, Tool, ToolContext, ToolRegistry, UpdateEmitter};
use bridge_api::ShellRunner;

/// Conversation state carried across turns and persisted by the session layer.
#[derive(Default)]
pub struct AgentContext {
    /// System prompt sent with every request. Recomposed by the session layer
    /// (or `prepare_request` hook) whenever the active tool set changes.
    pub system_prompt: String,
    /// Full message history of the current branch (including runtime `System`
    /// declaration messages and `Custom` extension messages).
    pub messages: Vec<AgentMessage>,
    /// Tools that are currently active and executable in this run.
    pub tools: Vec<Arc<dyn Tool>>,
}

impl AgentContext {
    pub fn new(system_prompt: String, tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            system_prompt,
            messages: Vec::new(),
            tools,
        }
    }

    /// Declarations of the currently active tools, in activation order.
    pub fn active_declarations(&self) -> Vec<ToolDeclaration> {
        self.tools.iter().map(|t| t.declaration()).collect()
    }

    pub fn active_tool_names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.declaration().name).collect()
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.declaration().name == name)
    }

    /// Last message in context, if any.
    pub fn last_message(&self) -> Option<&AgentMessage> {
        self.messages.last()
    }
}

/// Compute the active tool set for a requested list of names, following the
/// Pi exposure rules (design 6.3.1 / 6.1.5):
/// - `Core` tools are always included (cannot be turned off);
/// - `Hidden` tools and unknown names are silently ignored;
/// - `Active` / `Deferred` tools are included only when explicitly listed;
/// - the result keeps `Core` tools first (registration order) then the
///   requested tools in requested order, deduplicated.
pub fn resolve_active_tools(registry: &ToolRegistry, requested: &[String]) -> Vec<Arc<dyn Tool>> {
    let mut out: Vec<Arc<dyn Tool>> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for tool in registry.tools() {
        let decl = tool.declaration();
        if decl.exposure == agent_protocol::ToolExposure::Core {
            seen.push(decl.name.clone());
            out.push(tool);
        }
    }
    for name in requested {
        if seen.iter().any(|n| n == name) {
            continue;
        }
        if let Some(tool) = registry.get(name) {
            let decl = tool.declaration();
            if decl.is_activatable() {
                seen.push(name.clone());
                out.push(tool);
            }
        }
    }
    out
}

/// Default active tool names for a new session (design 6.1):
/// every `Core` tool plus every `Active` tool that defaults to active.
pub fn default_active_tool_names(registry: &ToolRegistry) -> Vec<String> {
    registry
        .declarations()
        .into_iter()
        .filter(|d| d.is_active_by_default())
        .map(|d| d.name)
        .collect()
}

/// Immutable configuration for one or more agent runs against a session.
/// Cheap to clone (everything is an `Arc` or plain data).
#[derive(Clone)]
pub struct AgentLoopConfig {
    pub model_client: Arc<dyn ModelClient>,
    pub model_resolver: Arc<dyn ModelResolver>,
    pub provider: String,
    pub model_id: String,
    pub thinking_level: ThinkingLevel,
    pub session_id: String,
    /// Shared session working directory (updated by `bash workdir`).
    pub cwd: Arc<RwLock<String>>,
    pub max_tokens: Option<u32>,
    pub shell: Arc<dyn ShellRunner>,
    pub file_queue: Arc<FileMutationQueue>,
    pub bash: BashSettings,
    pub queues: Arc<dyn MessageQueues>,
    pub events: Arc<dyn EventSink>,
    pub hooks: Arc<dyn AgentLoopHooks>,
    /// Stable prompt parts used to recompose the system prompt when tools change.
    pub prompt_parts: SystemPromptParts,
}

impl AgentLoopConfig {
    pub fn shared_cwd(path: impl Into<String>) -> Arc<RwLock<String>> {
        Arc::new(RwLock::new(path.into()))
    }

    /// Current value of the shared session cwd.
    pub fn current_cwd(&self) -> String {
        self.cwd
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Build the per-call tool context. `cancel` must be a child token of the
    /// run's root token so aborting the run cancels every running tool.
    pub fn tool_context(
        &self,
        updates: UpdateEmitter,
        supports_images: bool,
        cancel: CancellationToken,
    ) -> ToolContext {
        let cwd_handle = self.cwd.clone();
        let session_id = self.session_id.clone();
        let mut bash = self.bash.clone();
        if !bash.session_env.contains_key("PI_SESSION_ID") {
            bash.session_env
                .insert("PI_SESSION_ID".into(), session_id.clone());
        }
        bash.session_env
            .entry("PI_PROVIDER".into())
            .or_insert_with(|| self.provider.clone());
        bash.session_env
            .entry("PI_MODEL".into())
            .or_insert_with(|| self.model_id.clone());
        bash.session_env
            .entry("PI_REASONING_LEVEL".into())
            .or_insert_with(|| self.thinking_level.as_str().to_string());
        ToolContext {
            session_id,
            cwd: self.current_cwd(),
            cancel,
            shell: self.shell.clone(),
            file_queue: self.file_queue.clone(),
            updates,
            cwd_setter: Arc::new(move |new_cwd: String| match cwd_handle.write() {
                Ok(mut g) => *g = new_cwd,
                Err(poisoned) => *poisoned.into_inner() = new_cwd,
            }),
            supports_images,
            bash,
        }
    }
}

/// Mutable per-run state exposed to loop hooks.
#[derive(Clone)]
pub struct AgentRunState {
    pub provider: String,
    pub model_id: String,
    pub thinking_level: ThinkingLevel,
    pub resolved_model: ResolvedModel,
    pub last_usage: Option<agent_protocol::Usage>,
    /// 0-based index of the current turn within this run.
    pub turn_index: u32,
}

/// Extra env keys helper (keeps `BTreeMap` import used in docs/tests).
pub fn empty_env() -> BTreeMap<String, String> {
    BTreeMap::new()
}
