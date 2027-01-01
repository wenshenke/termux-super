//! Composite loop hooks: forwards every lifecycle callback to the extension
//! host, and adds the runtime's automatic compaction trigger on
//! `prepare_next_turn`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use agent_core::context::{AgentContext, AgentRunState};
use agent_core::hooks::{AgentLoopHooks, BeforeToolCallDecision, HookError, TurnDecision};
use agent_core::tools::ToolInvocation;
use agent_protocol::{AgentEventPayload, AgentMessage, ToolResultPayload};
use extension_host::ExtensionHost;
use session_store::config::Settings;
use session_store::estimate_context_tokens;
use session_store::session::SessionFile;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::compaction;
use crate::event_bus::EventBus;
use crate::models::ModelsBackend;

/// Shared, cloneable access the composite hooks need during a run.
#[derive(Clone)]
pub(crate) struct HooksShared {
    pub host: Arc<ExtensionHost>,
    pub models: ModelsBackend,
    pub session: Arc<Mutex<SessionFile>>,
    pub settings: Settings,
    pub bus: Arc<EventBus>,
    pub run_state: Arc<RwLock<agent_protocol::RunState>>,
    pub compaction_in_progress: Arc<AtomicBool>,
}

/// Composite hooks delegating to the extension host plus runtime compaction.
pub(crate) struct RuntimeHooks {
    pub shared: HooksShared,
}

impl RuntimeHooks {
    pub fn new(shared: HooksShared) -> Self {
        Self { shared }
    }

    async fn maybe_auto_compact(
        &self,
        ctx: &mut AgentContext,
        state: &mut AgentRunState,
        cancel: &CancellationToken,
    ) -> Result<(), HookError> {
        let threshold = self.shared.settings.compaction_threshold_ratio;
        let window = state.resolved_model.context_window;
        if window == 0 {
            return Ok(());
        }
        let tokens = estimate_context_tokens(&ctx.messages);
        let ratio = tokens as f32 / window as f32;
        if ratio < threshold.clamp(0.05, 0.95) {
            return Ok(());
        }
        if self
            .shared
            .compaction_in_progress
            .swap(true, Ordering::SeqCst)
        {
            return Ok(());
        }

        *self.shared.run_state.write().unwrap() = agent_protocol::RunState::Compacting;
        self.shared
            .bus
            .emit_payload(AgentEventPayload::CompactionStart {
                reason: agent_protocol::CompactionReason::Auto,
            });

        let keep_recent = self.shared.settings.keep_recent_tokens_on_compact;
        let outcome = compaction::summarize(
            &self.shared.models.client,
            &self.shared.models.resolver,
            &state.provider,
            &state.model_id,
            &ctx.messages,
            keep_recent,
            None,
            cancel,
        )
        .await;

        match outcome {
            Ok(outcome) => {
                if outcome.keep_from_index < ctx.messages.len() {
                    let kept: Vec<AgentMessage> = ctx.messages[outcome.keep_from_index..].to_vec();
                    let summary_msg = AgentMessage::System {
                        content: format!("[上下文压缩摘要]\n\n{}", outcome.summary),
                        tools_added: Vec::new(),
                        tools_removed: Vec::new(),
                        timestamp: agent_protocol::now_ms(),
                    };
                    ctx.messages = std::iter::once(summary_msg).chain(kept).collect();
                    if let Ok(mut session) = self.shared.session.try_lock() {
                        let _ = session.append_compaction(
                            outcome.summary.clone(),
                            String::new(),
                            outcome.tokens_before,
                        );
                    }
                }
                self.shared
                    .bus
                    .emit_payload(AgentEventPayload::CompactionEnd {
                        summary: Some(outcome.summary),
                        tokens_before: Some(outcome.tokens_before),
                        tokens_after: Some(outcome.tokens_after),
                        error: None,
                    });
            }
            Err(e) => {
                self.shared
                    .bus
                    .emit_payload(AgentEventPayload::CompactionEnd {
                        summary: None,
                        tokens_before: None,
                        tokens_after: None,
                        error: Some(e.message),
                    });
            }
        }

        self.shared
            .compaction_in_progress
            .store(false, Ordering::SeqCst);
        *self.shared.run_state.write().unwrap() = agent_protocol::RunState::Idle;
        Ok(())
    }
}

#[async_trait::async_trait]
impl AgentLoopHooks for RuntimeHooks {
    async fn before_agent_start(
        &self,
        ctx: &mut AgentContext,
        state: &mut AgentRunState,
    ) -> Result<(), HookError> {
        self.shared.host.before_agent_start(ctx, state).await
    }

    async fn prepare_next_turn(
        &self,
        ctx: &mut AgentContext,
        state: &mut AgentRunState,
        cancel: &CancellationToken,
    ) -> Result<(), HookError> {
        self.shared
            .host
            .prepare_next_turn(ctx, state, cancel)
            .await?;
        self.maybe_auto_compact(ctx, state, cancel).await
    }

    async fn prepare_request(
        &self,
        ctx: &mut AgentContext,
        state: &mut AgentRunState,
    ) -> Result<(), HookError> {
        self.shared.host.prepare_request(ctx, state).await
    }

    async fn transform_context(
        &self,
        messages: &mut Vec<AgentMessage>,
        ctx: &AgentContext,
    ) -> Result<(), HookError> {
        self.shared.host.transform_context(messages, ctx).await
    }

    async fn before_tool_call(
        &self,
        ctx: &AgentContext,
        call: &ToolInvocation,
    ) -> Option<BeforeToolCallDecision> {
        self.shared.host.before_tool_call(ctx, call).await
    }

    async fn after_tool_call(
        &self,
        ctx: &AgentContext,
        call: &ToolInvocation,
        result: &mut ToolResultPayload,
    ) {
        self.shared.host.after_tool_call(ctx, call, result).await;
    }

    async fn finish_turn(
        &self,
        ctx: &AgentContext,
        state: &AgentRunState,
        assistant: &AgentMessage,
        tool_results: &[AgentMessage],
    ) -> TurnDecision {
        self.shared
            .host
            .finish_turn(ctx, state, assistant, tool_results)
            .await
    }
}
