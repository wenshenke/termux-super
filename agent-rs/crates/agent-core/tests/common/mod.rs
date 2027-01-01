//! Shared test fixtures: scripted model client, event collector, config
//! builder. All tests run offline against a temp working directory.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use agent_core::hooks::{EventSink, NoopHooks};
use agent_core::model::ProviderApi;
use agent_core::model::{
    ModelClient, ModelError, ModelInfo, ModelRequest, ModelResolver, ModelStream, ResolvedModel,
};
use agent_core::prompt::default_prompt_parts;
use agent_core::queue::AgentQueues;
use agent_core::shell::LocalShellRunner;
use agent_core::tools::core_tools;
use agent_core::tools::Tool;
use agent_core::{
    AgentContext, AgentLoopConfig, BashSettings, FileMutationQueue, ToolContext, UpdateEmitter,
};
use agent_protocol::{AgentEventPayload, AgentMessage, AssistantDelta, StopReason, ThinkingLevel};
use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Scripted model: one vector of deltas per model turn.
#[derive(Default)]
pub struct ScriptedModel {
    pub turns: Vec<Vec<AssistantDelta>>,
    pub current: Mutex<usize>,
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        let idx = {
            let mut c = self.current.lock().unwrap();
            let i = *c;
            *c += 1;
            i
        };
        let script = self.turns.get(idx).cloned().unwrap_or_default();
        let (tx, rx) = mpsc::channel::<AssistantDelta>(32);
        tokio::spawn(async move {
            for ev in script {
                if tx.send(ev).await.is_err() {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

/// Resolver returning a fixed mock endpoint.
pub struct MockResolver {
    pub provider: String,
    pub model_id: String,
}

#[async_trait]
impl ModelResolver for MockResolver {
    async fn resolve(&self, _provider: &str, _model_id: &str) -> Result<ResolvedModel, ModelError> {
        Ok(mock_model(&self.provider, &self.model_id))
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        Vec::new()
    }
}

pub fn mock_model(provider: &str, model_id: &str) -> ResolvedModel {
    ResolvedModel {
        provider: provider.to_string(),
        model_id: model_id.to_string(),
        api: ProviderApi::Anthropic,
        base_url: "http://localhost".to_string(),
        api_key: "test-key".to_string(),
        headers: Vec::new(),
        context_window: 32_768,
        max_tokens: 4_096,
        supports_images: false,
        supports_reasoning: true,
    }
}

/// Collects every event payload the loop emits.
#[derive(Default)]
pub struct EventCollector {
    pub events: Mutex<Vec<AgentEventPayload>>,
}

impl EventCollector {
    pub fn snapshot(&self) -> Vec<AgentEventPayload> {
        self.events.lock().unwrap().clone()
    }

    pub fn types(&self) -> Vec<&'static str> {
        self.snapshot().iter().map(|e| e.type_name()).collect()
    }

    pub fn count(&self, name: &str) -> usize {
        self.types().iter().filter(|t| **t == name).count()
    }
}

impl EventSink for EventCollector {
    fn emit(&self, payload: AgentEventPayload) {
        self.events.lock().unwrap().push(payload);
    }
}

/// Build a config wired to the given model client / resolver / queues / events.
pub fn make_config(
    model: Arc<dyn ModelClient>,
    resolver: Arc<dyn ModelResolver>,
    queues: Arc<AgentQueues>,
    events: Arc<dyn EventSink>,
    cwd: &str,
) -> AgentLoopConfig {
    AgentLoopConfig {
        model_client: model,
        model_resolver: resolver,
        provider: "mock".to_string(),
        model_id: "mock-model".to_string(),
        thinking_level: ThinkingLevel::Off,
        session_id: "test-session".to_string(),
        cwd: AgentLoopConfig::shared_cwd(cwd),
        max_tokens: Some(4_096),
        shell: Arc::new(LocalShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        bash: BashSettings::default(),
        queues,
        events,
        hooks: Arc::new(NoopHooks),
        prompt_parts: default_prompt_parts(None, None),
    }
}

/// Build a context preloaded with the four core tools.
pub fn make_context(_cwd: &str) -> AgentContext {
    AgentContext::new(String::new(), core_tools())
}

/// Build a context with a custom tool list (replaces the defaults).
pub fn make_context_with_tools(_cwd: &str, tools: Vec<Arc<dyn Tool>>) -> AgentContext {
    AgentContext::new(String::new(), tools)
}

/// Build a minimal [`ToolContext`] for direct tool unit tests.
pub fn make_tool_context(cwd: &str, supports_images: bool) -> ToolContext {
    ToolContext {
        session_id: "test-session".into(),
        cwd: cwd.to_string(),
        cancel: CancellationToken::new(),
        shell: Arc::new(LocalShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        updates: UpdateEmitter::noop(),
        cwd_setter: Arc::new(|_: String| {}),
        supports_images,
        bash: BashSettings::default(),
    }
}

/// Convenience: a plain user message.
pub fn user_text(text: &str) -> AgentMessage {
    AgentMessage::user_text(text.to_string())
}

/// A turn that just finishes with assistant text.
pub fn done_text(text: &str) -> Vec<AssistantDelta> {
    vec![
        AssistantDelta::TextStart,
        AssistantDelta::TextDelta {
            delta: text.to_string(),
        },
        AssistantDelta::TextEnd,
        AssistantDelta::Done {
            message: agent_protocol::AgentMessage::Assistant {
                content: vec![agent_protocol::AssistantContent::Text {
                    text: text.to_string(),
                }],
                api: None,
                provider: None,
                model: None,
                usage: None,
                stop_reason: Some(agent_protocol::StopReason::Stop),
                error_message: None,
                timestamp: agent_protocol::now_ms(),
            },
        },
    ]
}

/// One tool call to emit in a scripted turn.
pub struct ToolCallSpec {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// A turn that finishes with one or more tool calls.
pub fn toolcall_script(calls: Vec<ToolCallSpec>, stop: StopReason) -> Vec<AssistantDelta> {
    let mut events = Vec::new();
    let mut content = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        events.push(AssistantDelta::ToolCallStart {
            index,
            id: call.id.clone(),
            name: call.name.clone(),
        });
        events.push(AssistantDelta::ToolCallDelta {
            index,
            delta: call.arguments.clone(),
        });
        events.push(AssistantDelta::ToolCallEnd { index });
        content.push(agent_protocol::AssistantContent::ToolCall {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments_json: call.arguments.clone(),
            raw_arguments: None,
        });
    }
    events.push(AssistantDelta::Done {
        message: agent_protocol::AgentMessage::Assistant {
            content,
            api: None,
            provider: None,
            model: None,
            usage: None,
            stop_reason: Some(stop),
            error_message: None,
            timestamp: agent_protocol::now_ms(),
        },
    });
    events
}
