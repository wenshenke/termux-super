//! [`ExtensionHost`]: assembles built-in extensions, the active tool set,
//! slash commands and the external subprocess manager, and dispatches kernel
//! loop hooks to registered extension handlers.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use agent_core::context::{resolve_active_tools, AgentContext, AgentRunState};
use agent_core::hooks::{AgentLoopHooks, BeforeToolCallDecision, HookError, TurnDecision};
use agent_core::tools::{Tool, ToolInvocation, ToolRegistry};
use agent_protocol::{AgentMessage, ToolResultPayload};
use tokio_util::sync::CancellationToken;

use crate::active_tools::ActiveToolSet;
use crate::api::{CommandHandler, CommandSpec, ExtensionApi, RegistrationBuffer};
use crate::error::{ExtensionError, ExtensionResult};
use crate::extension::Extension;
use crate::external::{ExternalConfig, ExternalExtensionManager};
use crate::hooks::{HookRegistrations, InputResolution, SyncHandler, ToolSearchView};
use crate::proxy::ProxyTool;
use crate::services::HostServices;
use crate::tool_search::ToolSearchTool;

/// A registered slash command.
pub struct RegisteredCommand {
    pub spec: CommandSpec,
    pub handler: CommandHandler,
}

/// Assembles and drives every extension attached to one agent session.
pub struct ExtensionHost {
    services: Arc<HostServices>,
    active: Arc<ActiveToolSet>,
    search_view: Arc<ToolSearchView>,
    extensions: Vec<Arc<dyn Extension>>,
    commands: HashMap<String, RegisteredCommand>,
    hooks: HookRegistrations,
    external: Arc<ExternalExtensionManager>,
    /// Snapshot of every registered tool, captured once [`init_all`]
    /// completes. The host holds only a weak registry view, so this snapshot
    /// lets it rebuild the active tool list without retaining a strong
    /// registry reference.
    registry_tools: OnceLock<Vec<Arc<dyn Tool>>>,
}

impl ExtensionHost {
    /// Build a host with the injected runtime services and shared registry.
    ///
    /// The registry is held only as a weak read view; initialization borrows
    /// it mutably through [`init_all`](Self::init_all).
    pub fn new(
        services: HostServices,
        registry: Arc<ToolRegistry>,
        external_config: ExternalConfig,
    ) -> Self {
        let active = Arc::new(ActiveToolSet::new(services.on_active_tools_changed.clone()));
        Self::with_active(services, registry, external_config, active)
    }

    /// Build a host reusing a caller-supplied active tool set (tests /
    /// embedders that need to observe or drive activation directly).
    pub fn with_active(
        services: HostServices,
        registry: Arc<ToolRegistry>,
        external_config: ExternalConfig,
        active: Arc<ActiveToolSet>,
    ) -> Self {
        let search_view = Arc::new(ToolSearchView {
            registry: RwLock::new(Arc::downgrade(&registry)),
            active: active.clone(),
        });
        let external = Arc::new(ExternalExtensionManager::new(
            external_config,
            Arc::new(services.clone()),
        ));
        Self {
            services: Arc::new(services),
            active,
            search_view,
            extensions: Vec::new(),
            commands: HashMap::new(),
            hooks: HookRegistrations::default(),
            external,
            registry_tools: OnceLock::new(),
        }
    }

    /// Attach a built-in extension instance (initialization deferred to
    /// [`init_all`](Self::init_all)).
    pub fn register_extension(&mut self, extension: Arc<dyn Extension>) {
        self.extensions.push(extension);
    }

    /// Initialize every attached extension and discover external extensions.
    ///
    /// Registration buffers are applied to the supplied registry after each
    /// extension's `init` returns. The registry is borrowed mutably for the
    /// duration of initialization; afterwards the host only holds read views
    /// through [`ToolSearchView`].
    pub async fn init_all(&mut self, registry: &mut ToolRegistry) -> ExtensionResult<()> {
        // The built-in meta-tool is always present.
        registry
            .register(Arc::new(ToolSearchTool::new(self.search_view.clone())))
            .map_err(|e| ExtensionError::Other(e.to_string()))?;

        for extension in &self.extensions.clone() {
            let mut buffer = RegistrationBuffer::default();
            let mut api = ExtensionApi::new(
                extension.name(),
                &self.services,
                &self.active,
                registry,
                &mut buffer,
            );
            extension
                .init(&mut api)
                .await
                .map_err(|e| ExtensionError::init(extension.name(), e.to_string()))?;

            for (decl, handler) in buffer.tools {
                let proxy = ProxyTool::new(decl, handler);
                registry
                    .register(Arc::new(proxy))
                    .map_err(|e| ExtensionError::Other(e.to_string()))?;
            }
            for (name, spec, handler) in buffer.commands {
                self.commands
                    .insert(name, RegisteredCommand { spec, handler });
            }
            self.hooks
                .session_start
                .append(&mut buffer.hooks.session_start);
            self.hooks
                .session_shutdown
                .append(&mut buffer.hooks.session_shutdown);
            self.hooks
                .before_agent_start
                .append(&mut buffer.hooks.before_agent_start);
            self.hooks.context.append(&mut buffer.hooks.context);
            self.hooks
                .before_tool_call
                .append(&mut buffer.hooks.before_tool_call);
            self.hooks
                .after_tool_call
                .append(&mut buffer.hooks.after_tool_call);
            self.hooks.input.append(&mut buffer.hooks.input);
            self.hooks.finish_turn.append(&mut buffer.hooks.finish_turn);
        }

        self.active.seed(registry).await;
        self.external
            .clone()
            .discover_and_initialize()
            .await
            .map_err(|e| ExtensionError::External("manager".into(), e.to_string()))?;
        for proxy in self.external.drain_proxies() {
            registry
                .register(proxy)
                .map_err(|e| ExtensionError::Other(e.to_string()))?;
        }
        self.registry_tools.set(registry.tools()).ok();
        Ok(())
    }

    /// Initialize all registered extensions and return the fully populated
    /// registry `Arc` (freshly allocated, with the host's Weak view bound to
    /// it).
    ///
    /// This is the [`Arc<ToolRegistry>`]-friendly counterpart of
    /// [`init_all`](Self::init_all): the registry `Arc` must be uniquely held.
    /// The host takes ownership, runs the same registration / external-extension
    /// / snapshot logic, then re-allocates the `Arc` and rebinds the weak view
    /// so `tool_search` and active-tool lookups can upgrade it.
    pub async fn init_all_arc(
        &mut self,
        registry: Arc<ToolRegistry>,
    ) -> ExtensionResult<Arc<ToolRegistry>> {
        let mut owned = Arc::try_unwrap(registry).map_err(|_| {
            ExtensionError::Other(
                "init_all_arc requires the registry Arc to be uniquely held".into(),
            )
        })?;
        self.init_all(&mut owned).await?;
        let arc = Arc::new(owned);
        self.search_view.rebind(&arc);
        Ok(arc)
    }

    /// Snapshot of registered slash commands for the command palette.
    pub fn commands(&self) -> Vec<(String, CommandSpec)> {
        self.commands
            .iter()
            .map(|(name, cmd)| (name.clone(), cmd.spec.clone()))
            .collect()
    }

    /// Resolve raw user input through the extension `input` chain, registered
    /// commands and prompt templates.
    pub async fn handle_input(&self, raw: &str) -> InputResolution {
        for handler in &self.hooks.input {
            match handler(raw).await {
                InputResolution::Unchanged => continue,
                other => return other,
            }
        }

        let trimmed = raw.trim();
        let Some(rest) = trimmed.strip_prefix('/') else {
            return InputResolution::Unchanged;
        };
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or_default().trim().to_string();
        let args = parts.next().unwrap_or_default();

        if let Some(cmd) = self.commands.get(&name) {
            return match (cmd.handler)(args).await {
                crate::services::CommandAction::Noop
                | crate::services::CommandAction::Notify(_) => InputResolution::HandledLocally,
                crate::services::CommandAction::InsertPrompt(text) => InputResolution::Prompt(text),
            };
        }

        if self.external.has_command(&name) {
            return match self.external.invoke_command(&name, args).await {
                crate::services::CommandAction::Noop
                | crate::services::CommandAction::Notify(_) => InputResolution::HandledLocally,
                crate::services::CommandAction::InsertPrompt(text) => InputResolution::Prompt(text),
            };
        }

        if let Some(expanded) = (self.services.prompt_template_resolver)(&name, args) {
            return InputResolution::Prompt(expanded);
        }
        InputResolution::Unchanged
    }

    /// Fire the `session_start` lifecycle hooks.
    pub async fn fire_session_start(&self) {
        self.dispatch_sync(&self.hooks.session_start).await;
    }

    /// Fire the `session_shutdown` lifecycle hooks and stop external extensions.
    pub async fn dispose(&self) {
        self.dispatch_sync(&self.hooks.session_shutdown).await;
        self.external.dispose().await;
        self.services.ui_prompts.drop_all();
    }

    /// Answer a pending `ui_request_input` prompt.
    pub fn respond_ui_prompt(&self, prompt_id: &str, value: Option<serde_json::Value>) {
        self.services.ui_prompts.respond(prompt_id, value);
    }

    /// Shared active tool set.
    pub fn active_tools(&self) -> Arc<ActiveToolSet> {
        self.active.clone()
    }

    /// Shared read view used by `tool_search` and active-tool queries.
    pub fn search_view(&self) -> Arc<ToolSearchView> {
        self.search_view.clone()
    }

    /// Rebuild the kernel context's active tool list from the shared active
    /// set, following the exposure rules against the registry.
    fn sync_active_tools(&self, ctx: &mut AgentContext) {
        let names = self.active.active_names();
        if let Some(registry) = self.search_view.upgrade_registry() {
            ctx.tools = resolve_active_tools(&registry, &names);
            return;
        }
        // Weak view is unavailable (e.g. the caller unwrapped the registry
        // for initialization): resolve against the post-init snapshot instead.
        let Some(snapshot) = self.registry_tools.get() else {
            return;
        };
        let mut registry = ToolRegistry::default();
        for tool in snapshot {
            let _ = registry.register(tool.clone());
        }
        ctx.tools = resolve_active_tools(&registry, &names);
    }

    /// External subprocess extension manager.
    pub fn external(&self) -> Arc<ExternalExtensionManager> {
        self.external.clone()
    }

    async fn dispatch_sync(&self, handlers: &[SyncHandler]) {
        for handler in handlers {
            if let Err(e) = handler().await {
                self.services.emit_error(e.to_string());
            }
        }
    }
}

#[async_trait::async_trait]
impl AgentLoopHooks for ExtensionHost {
    async fn before_agent_start(
        &self,
        ctx: &mut AgentContext,
        _state: &mut AgentRunState,
    ) -> Result<(), HookError> {
        self.sync_active_tools(ctx);
        self.dispatch_sync(&self.hooks.before_agent_start).await;
        Ok(())
    }

    async fn prepare_next_turn(
        &self,
        ctx: &mut AgentContext,
        _state: &mut AgentRunState,
        _cancel: &CancellationToken,
    ) -> Result<(), HookError> {
        self.sync_active_tools(ctx);
        Ok(())
    }

    async fn transform_context(
        &self,
        messages: &mut Vec<AgentMessage>,
        ctx: &AgentContext,
    ) -> Result<(), HookError> {
        for handler in &self.hooks.context {
            if let Err(e) = handler(messages, ctx).await {
                self.services.emit_error(e.to_string());
            }
        }
        Ok(())
    }

    async fn before_tool_call(
        &self,
        _ctx: &AgentContext,
        call: &ToolInvocation,
    ) -> Option<BeforeToolCallDecision> {
        let mut decision = BeforeToolCallDecision::Proceed {
            arguments: call.arguments.clone(),
        };
        for handler in &self.hooks.before_tool_call {
            match handler(call).await {
                Some(BeforeToolCallDecision::Cancel { reason }) => {
                    return Some(BeforeToolCallDecision::Cancel { reason })
                }
                Some(BeforeToolCallDecision::Proceed { arguments }) => {
                    decision = BeforeToolCallDecision::Proceed { arguments };
                }
                None => {}
            }
        }
        Some(decision)
    }

    async fn after_tool_call(
        &self,
        _ctx: &AgentContext,
        call: &ToolInvocation,
        result: &mut ToolResultPayload,
    ) {
        for handler in &self.hooks.after_tool_call {
            handler(call, result).await;
        }
        let _ = call;
    }

    async fn finish_turn(
        &self,
        _ctx: &AgentContext,
        _state: &AgentRunState,
        _assistant: &AgentMessage,
        _tool_results: &[AgentMessage],
    ) -> TurnDecision {
        for handler in &self.hooks.finish_turn {
            if let Err(e) = handler().await {
                self.services.emit_error(e.to_string());
            }
        }
        TurnDecision::Continue
    }
}

/// Convenience re-export used by the runtime when constructing the host.
pub use crate::hooks::ToolSearchView as HostSearchView;
