//! [`ExtensionApi`]: the capability surface handed to an extension during
//! `init` (design 6.2.1). Registration calls are buffered; the host applies
//! them to the runtime registry after `init` returns, which avoids handing
//! extensions a mutable `ToolRegistry` reference.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_core::tools::{ToolContext, ToolInvocation, ToolRegistry};
use agent_protocol::{
    AgentMessage, NoticeLevel, ToolDeclaration, ToolResultPayload, UiPromptKind, UiPromptOption,
};
use bridge_api::{BridgeError, ShellOutput, ShellRequest};
use futures::future::BoxFuture;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::active_tools::ActiveToolSet;
use crate::error::{ExtensionError, ExtensionResult};
use crate::hooks::{HookHandler, HookRegistrations, InputResolution};
use crate::services::{CommandAction, HostServices, InputRequest};

/// Behaviour half of a registered tool.
pub type ToolHandler =
    Arc<dyn Fn(ToolInvocation, ToolContext) -> BoxFuture<'static, ToolResultPayload> + Send + Sync>;

/// Behaviour half of a registered slash command.
pub type CommandHandler = Arc<dyn Fn(&str) -> BoxFuture<'static, CommandAction> + Send + Sync>;

/// Human description of a slash command.
#[derive(Debug, Clone)]
pub struct CommandSpec {
    /// Short description shown in the command palette / help.
    pub description: String,
    /// Optional argument hint, e.g. `[url]`.
    pub args_hint: Option<String>,
}

impl CommandSpec {
    pub fn new(description: impl Into<String>, args_hint: Option<String>) -> Self {
        Self {
            description: description.into(),
            args_hint,
        }
    }
}

/// Registrations collected from one extension initialization.
#[derive(Default)]
pub struct RegistrationBuffer {
    pub tools: Vec<(ToolDeclaration, ToolHandler)>,
    pub commands: Vec<(String, CommandSpec, CommandHandler)>,
    pub hooks: HookRegistrations,
}

impl RegistrationBuffer {
    /// Whether the buffer contains any tool.
    pub fn has_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|(d, _)| d.name == name)
    }
}

/// The API surface passed to [`Extension::init`](crate::extension::Extension).
pub struct ExtensionApi<'a> {
    extension_name: &'a str,
    services: &'a HostServices,
    active_tools: &'a ActiveToolSet,
    registry: &'a ToolRegistry,
    buffer: &'a mut RegistrationBuffer,
}

impl<'a> ExtensionApi<'a> {
    pub(crate) fn new(
        extension_name: &'a str,
        services: &'a HostServices,
        active_tools: &'a ActiveToolSet,
        registry: &'a ToolRegistry,
        buffer: &'a mut RegistrationBuffer,
    ) -> Self {
        Self {
            extension_name,
            services,
            active_tools,
            registry,
            buffer,
        }
    }

    /// Name of the extension currently initializing.
    pub fn extension_name(&self) -> &str {
        self.extension_name
    }

    // ---- tools ----------------------------------------------------------

    /// Register a model-callable tool.
    ///
    /// The handler receives the parsed invocation and the shared tool context;
    /// it must never panic on bad input. Empty names and duplicates are
    /// rejected with a clear error.
    pub fn register_tool<F, Fut>(
        &mut self,
        decl: ToolDeclaration,
        handler: F,
    ) -> ExtensionResult<()>
    where
        F: Fn(ToolInvocation, ToolContext) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ToolResultPayload> + Send + 'static,
    {
        if decl.name.trim().is_empty() {
            return Err(ExtensionError::registration("tool name must not be empty"));
        }
        if self.registry.contains(&decl.name) || self.buffer.has_tool(&decl.name) {
            return Err(ExtensionError::registration(format!(
                "tool '{}' is already registered",
                decl.name
            )));
        }
        let wrapped: ToolHandler = Arc::new(move |inv, ctx| Box::pin(handler(inv, ctx)));
        self.buffer.tools.push((decl, wrapped));
        Ok(())
    }

    // ---- commands --------------------------------------------------------

    /// Register a human slash command (never exposed to the model as a tool).
    pub fn register_command<F, Fut>(
        &mut self,
        name: &str,
        spec: CommandSpec,
        handler: F,
    ) -> ExtensionResult<()>
    where
        F: Fn(&str) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = CommandAction> + Send + 'static,
    {
        let trimmed = name.trim().trim_start_matches('/');
        if trimmed.is_empty() {
            return Err(ExtensionError::registration(
                "command name must not be empty",
            ));
        }
        if self.buffer.commands.iter().any(|(n, _, _)| n == trimmed) {
            return Err(ExtensionError::registration(format!(
                "command '/{trimmed}' is already registered"
            )));
        }
        let wrapped: CommandHandler = Arc::new(move |args| Box::pin(handler(args)));
        self.buffer
            .commands
            .push((trimmed.to_string(), spec, wrapped));
        Ok(())
    }

    // ---- hooks -----------------------------------------------------------

    /// Subscribe to the `session_start` lifecycle event.
    pub fn on_session_start<F, Fut>(&mut self, handler: F)
    where
        F: Fn() -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ExtensionResult> + Send + 'static,
    {
        let wrapped: crate::hooks::SyncHandler = Arc::new(move || Box::pin(handler()));
        self.buffer.hooks.register(
            crate::hooks::EventName::SessionStart,
            HookHandler::Sync(wrapped),
        );
    }

    /// Subscribe to the `session_shutdown` lifecycle event.
    pub fn on_session_shutdown<F, Fut>(&mut self, handler: F)
    where
        F: Fn() -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ExtensionResult> + Send + 'static,
    {
        let wrapped: crate::hooks::SyncHandler = Arc::new(move || Box::pin(handler()));
        self.buffer.hooks.register(
            crate::hooks::EventName::SessionShutdown,
            HookHandler::Sync(wrapped),
        );
    }

    /// Subscribe to the `before_agent_start` event.
    pub fn on_before_agent_start<F, Fut>(&mut self, handler: F)
    where
        F: Fn() -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ExtensionResult> + Send + 'static,
    {
        let wrapped: crate::hooks::SyncHandler = Arc::new(move || Box::pin(handler()));
        self.buffer.hooks.register(
            crate::hooks::EventName::BeforeAgentStart,
            HookHandler::Sync(wrapped),
        );
    }

    /// Subscribe to the `context` transform event.
    pub fn on_context<F, Fut>(&mut self, handler: F)
    where
        F: Fn(&mut Vec<AgentMessage>, &agent_core::context::AgentContext) -> Fut
            + Clone
            + Send
            + Sync
            + 'static,
        Fut: Future<Output = ExtensionResult> + Send + 'static,
    {
        let wrapped: crate::hooks::ContextHandler =
            Arc::new(move |messages, ctx| Box::pin(handler(messages, ctx)));
        self.buffer.hooks.register(
            crate::hooks::EventName::Context,
            HookHandler::Context(wrapped),
        );
    }

    /// Subscribe to the `before_tool_call` event.
    pub fn on_before_tool_call<F, Fut>(&mut self, handler: F)
    where
        F: Fn(&ToolInvocation) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = Option<agent_core::hooks::BeforeToolCallDecision>> + Send + 'static,
    {
        let wrapped: crate::hooks::BeforeToolCallHandler =
            Arc::new(move |inv| Box::pin(handler(inv)));
        self.buffer.hooks.register(
            crate::hooks::EventName::BeforeToolCall,
            HookHandler::BeforeToolCall(wrapped),
        );
    }

    /// Subscribe to the `after_tool_call` event.
    pub fn on_after_tool_call<F, Fut>(&mut self, handler: F)
    where
        F: Fn(&ToolInvocation, &mut ToolResultPayload) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let wrapped: crate::hooks::AfterToolCallHandler =
            Arc::new(move |inv, result| Box::pin(handler(inv, result)));
        self.buffer.hooks.register(
            crate::hooks::EventName::AfterToolCall,
            HookHandler::AfterToolCall(wrapped),
        );
    }

    /// Subscribe to the `input` event (slash commands / template expansion).
    pub fn on_input<F, Fut>(&mut self, handler: F)
    where
        F: Fn(&str) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = InputResolution> + Send + 'static,
    {
        let wrapped: crate::hooks::InputHandler = Arc::new(move |raw| Box::pin(handler(raw)));
        self.buffer
            .hooks
            .register(crate::hooks::EventName::Input, HookHandler::Input(wrapped));
    }

    /// Subscribe to the end-of-turn event (may request the run to stop).
    pub fn on_finish_turn<F, Fut>(&mut self, handler: F)
    where
        F: Fn() -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = ExtensionResult> + Send + 'static,
    {
        let wrapped: crate::hooks::SyncHandler = Arc::new(move || Box::pin(handler()));
        self.buffer.hooks.finish_turn.push(wrapped);
    }

    // ---- active tools ----------------------------------------------------

    /// Replace the active tool set, enforcing the exposure rules.
    pub async fn set_active_tools(&self, names: &[String]) -> Vec<String> {
        self.active_tools.set_active(names, self.registry).await
    }

    /// Names of the currently active tools.
    pub fn get_active_tools(&self) -> Vec<String> {
        self.active_tools.active_names()
    }

    /// Every registered tool declaration (active and inactive).
    pub fn get_all_tools(&self) -> Vec<ToolDeclaration> {
        self.registry.declarations()
    }

    // ---- messages --------------------------------------------------------

    /// Insert a custom message into the session tree.
    pub fn send_message(
        &self,
        custom_type: String,
        content: Option<String>,
        display: bool,
        details: Option<Value>,
    ) {
        let msg = AgentMessage::Custom {
            custom_type,
            content,
            display,
            details,
            timestamp: agent_protocol::now_ms(),
        };
        (self.services.custom_message_sink)(msg);
    }

    /// Append a private state entry (never sent to the model).
    pub fn append_entry(&self, custom_type: String, data: Value) {
        let msg = AgentMessage::Custom {
            custom_type,
            content: None,
            display: false,
            details: Some(data),
            timestamp: agent_protocol::now_ms(),
        };
        (self.services.custom_message_sink)(msg);
    }

    // ---- shell / files ---------------------------------------------------

    /// Run a short external command through the shared shell runner.
    pub async fn exec(
        &self,
        command: &str,
        args: &[String],
        timeout_secs: Option<u64>,
    ) -> Result<ShellOutput, BridgeError> {
        let cmd = if args.is_empty() {
            command.to_string()
        } else {
            format!("{command} {}", args.join(" "))
        };
        let request = ShellRequest {
            command: cmd,
            workdir: None,
            timeout_secs,
            env: BTreeMap::new(),
            shell_path: None,
            cancel: CancellationToken::new(),
        };
        self.services.shell.run(request, Arc::new(|_| {})).await
    }

    /// Run `closure` holding the per-file mutation lock for `path`.
    pub async fn with_file_mutation_queue<T, F, Fut>(&self, path: &Path, closure: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        self.services.file_queue.with_lock(path, closure).await
    }

    // ---- UI --------------------------------------------------------------

    /// Post a light toast to the user (does not block the model flow).
    pub fn ui_notify(&self, message: String, level: NoticeLevel) {
        self.services
            .emit_notice(self.extension_name, message, level);
    }

    /// Set a persistent extension status label.
    pub fn ui_set_status(&self, key: String, text: String) {
        self.services.emit_status(self.extension_name, key, text);
    }

    /// Ask the human for input; resolves to `None` when unattached, on timeout,
    /// or when the prompt is cancelled.
    pub async fn ui_request_input(
        &self,
        kind: UiPromptKind,
        title: String,
        options: Vec<UiPromptOption>,
        timeout_ms: Option<u64>,
    ) -> Option<Value> {
        let duration = timeout_ms.map(Duration::from_millis);
        self.services
            .request_input(
                self.extension_name,
                InputRequest {
                    kind,
                    title,
                    options,
                    timeout: duration,
                },
            )
            .await
    }
}
