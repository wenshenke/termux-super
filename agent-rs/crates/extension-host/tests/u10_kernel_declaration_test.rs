//! U10 end-to-end: incremental tool declarations driven through the
//! [`ExtensionHost`] against the real agent-core loop.
//!
//! Scenario: a deferred tool registered by a built-in extension starts
//! inactive. A `finish_turn` hook activates it after the first turn and
//! deactivates it after the third turn. The next request after activation
//! carries exactly one `toolsAdded` system declaration, the following
//! request has no repeated declaration, and deactivation produces one
//! `toolsRemoved` declaration.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_core::agent_loop::run_agent_loop;
use agent_core::context::{resolve_active_tools, AgentContext, AgentLoopConfig};
use agent_core::hooks::{AgentLoopHooks, EventSink};
use agent_core::model::{
    ModelClient, ModelError, ModelInfo, ModelRequest, ModelResolver, ModelStream, ProviderApi,
    ResolvedModel,
};
use agent_core::prompt::default_prompt_parts;
use agent_core::queue::AgentQueues;
use agent_core::tools::{core_tools, BashSettings, ToolRegistry};
use agent_core::FileMutationQueue;
use agent_protocol::{
    AgentMessage, AssistantContent, AssistantDelta, ExecutionMode, StopReason, ThinkingLevel,
    ToolDeclaration, ToolExposure, ToolResultPayload,
};
use async_trait::async_trait;
use extension_host::external::ExternalConfig;
use extension_host::{ActiveToolSet, Extension, ExtensionApi, ExtensionHost, ExtensionResult};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use common::{MockEventSink, MockShellRunner};

/// Scripted model: one vector of deltas per model turn. Records the tool
/// names sent on each request so assertions can inspect the per-turn active
/// tool set.
struct ScriptedModel {
    turns: Vec<Vec<AssistantDelta>>,
    current: Mutex<usize>,
    recorded: Arc<Mutex<Vec<Vec<String>>>>,
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let idx = {
            let mut c = self.current.lock().unwrap();
            let i = *c;
            *c += 1;
            i
        };
        let tools: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
        self.recorded.lock().unwrap().push(tools);
        let script = self.turns.get(idx).cloned().unwrap_or_default();
        let (tx, rx) = tokio::sync::mpsc::channel::<AssistantDelta>(32);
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
struct MockResolver;

#[async_trait]
impl ModelResolver for MockResolver {
    async fn resolve(&self, _provider: &str, _model_id: &str) -> Result<ResolvedModel, ModelError> {
        Ok(ResolvedModel {
            provider: "mock".to_string(),
            model_id: "mock-model".to_string(),
            api: ProviderApi::Anthropic,
            base_url: "http://localhost".to_string(),
            api_key: "test-key".to_string(),
            headers: Vec::new(),
            context_window: 32_768,
            max_tokens: 4_096,
            supports_images: false,
            supports_reasoning: true,
        })
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        Vec::new()
    }
}

fn make_config(
    model: Arc<dyn ModelClient>,
    queues: Arc<AgentQueues>,
    events: Arc<dyn EventSink>,
    hooks: Arc<dyn AgentLoopHooks>,
) -> AgentLoopConfig {
    AgentLoopConfig {
        model_client: model,
        model_resolver: Arc::new(MockResolver),
        provider: "mock".to_string(),
        model_id: "mock-model".to_string(),
        thinking_level: ThinkingLevel::Off,
        session_id: "test-session".to_string(),
        cwd: AgentLoopConfig::shared_cwd("/tmp"),
        max_tokens: Some(4_096),
        shell: Arc::new(MockShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        bash: BashSettings::default(),
        queues,
        events,
        hooks,
        prompt_parts: default_prompt_parts(None, None),
    }
}

fn done_text(text: &str) -> Vec<AssistantDelta> {
    vec![
        AssistantDelta::TextStart,
        AssistantDelta::TextDelta {
            delta: text.to_string(),
        },
        AssistantDelta::TextEnd,
        AssistantDelta::Done {
            message: AgentMessage::Assistant {
                content: vec![AssistantContent::Text {
                    text: text.to_string(),
                }],
                api: None,
                provider: None,
                model: None,
                usage: None,
                stop_reason: Some(StopReason::Stop),
                error_message: None,
                timestamp: agent_protocol::now_ms(),
            },
        },
    ]
}

/// Count system declaration messages that added `name`.
fn added_count(msgs: &[AgentMessage], name: &str) -> usize {
    msgs.iter()
        .filter(|m| {
            matches!(m, AgentMessage::System { tools_added, .. }
                if tools_added.iter().any(|d| d.name == name))
        })
        .count()
}

/// Count system declaration messages that removed `name`.
fn removed_count(msgs: &[AgentMessage], name: &str) -> usize {
    msgs.iter()
        .filter(|m| {
            matches!(m, AgentMessage::System { tools_removed, .. }
                if tools_removed.iter().any(|n| n == name))
        })
        .count()
}

/// A built-in extension registering one deferred tool. Its finish-turn hook
/// activates the tool after turn 1 and deactivates it after turn 3, driving
/// the active set the same way the product's `tool_search` / command path does.
struct DeferredExt {
    active: Arc<ActiveToolSet>,
    counter: Arc<Mutex<usize>>,
}

#[async_trait]
impl Extension for DeferredExt {
    fn name(&self) -> &str {
        "u10-ext"
    }

    fn description(&self) -> Option<&str> {
        None
    }

    async fn init(&self, api: &mut ExtensionApi<'_>) -> ExtensionResult<()> {
        let decl = ToolDeclaration {
            name: "browser".to_string(),
            label: "Browser".to_string(),
            description: "Web browser deferred tool.".to_string(),
            prompt_snippet: Some("browser snippet".to_string()),
            prompt_guidelines: vec!["browser: open the visible tab".to_string()],
            parameters: json!({"type": "object"}),
            exposure: ToolExposure::Deferred,
            default_active: false,
            execution_mode: ExecutionMode::Parallel,
            source: Some("u10-ext".to_string()),
        };
        api.register_tool(decl, |_inv, _ctx| async move {
            ToolResultPayload::text("ok", None)
        })?;

        let active = self.active.clone();
        let counter = self.counter.clone();
        api.on_finish_turn(move || {
            let active = active.clone();
            let counter = counter.clone();
            async move {
                let n = {
                    let mut guard = counter.lock().unwrap();
                    *guard += 1;
                    *guard
                };
                match n {
                    1 => {
                        active.activate(&["browser".to_string()]).await;
                    }
                    3 => {
                        let keep: Vec<String> = active
                            .active_names()
                            .into_iter()
                            .filter(|x| x != "browser")
                            .collect();
                        active.set_active(&keep).await;
                    }
                    _ => {}
                }
                Ok(())
            }
        });
        Ok(())
    }
}

#[tokio::test]
async fn u10_kernel_declaration_add_once_no_repeat_then_remove() {
    let tmp = tempfile::TempDir::new().unwrap();
    let mut registry_arc = Arc::new(ToolRegistry::new());
    {
        let r = Arc::get_mut(&mut registry_arc).expect("registry unique");
        for tool in core_tools() {
            r.register(tool).expect("register core tool");
        }
    }

    let active = Arc::new(ActiveToolSet::new(Arc::new(|_| {})));
    let counter = Arc::new(Mutex::new(0usize));
    let ext = Arc::new(DeferredExt {
        active: active.clone(),
        counter: counter.clone(),
    });

    let services = common::test_services();
    let mut host = ExtensionHost::with_active(
        services,
        registry_arc.clone(),
        ExternalConfig {
            root_dir: tmp.path().to_path_buf(),
            env: BTreeMap::new(),
            python_bin: None,
        },
        active.clone(),
    );
    host.register_extension(ext);
    let mut registry = Arc::try_unwrap(registry_arc).expect("registry unique");
    host.init_all(&mut registry).await.expect("init host");
    let host = Arc::new(host);

    let queues = Arc::new(AgentQueues::default());
    // Continuation messages injected after turns 1, 2 and 3 keep the
    // scripted four-turn flow going. Follow-ups are only consumed when the
    // agent would otherwise stop, so they line up with each completed turn.
    for text in ["turn 2", "turn 3", "turn 4"] {
        queues.push_follow_up(AgentMessage::user_text(text));
    }
    let events = Arc::new(MockEventSink::new());
    let turns = vec![
        done_text("hi"),
        done_text("turn 2"),
        done_text("turn 3"),
        done_text("turn 4"),
    ];
    let recorded = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let model = Arc::new(ScriptedModel {
        turns,
        current: Mutex::new(0),
        recorded: recorded.clone(),
    });
    let config = make_config(model.clone(), queues.clone(), events.clone(), host.clone());

    // Initial context: core tools only (the deferred tool is inactive).
    let mut ctx = AgentContext::new(
        String::new(),
        resolve_active_tools(&registry, &host.active_tools().active_names()),
    );

    let outcome = run_agent_loop(
        &mut ctx,
        vec![AgentMessage::user_text("hi")],
        &config,
        CancellationToken::new(),
    )
    .await;
    assert!(
        outcome.error.is_none(),
        "run ended in error: {:?}",
        outcome.error
    );

    let recorded: Vec<Vec<String>> = recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 4, "four scripted model requests");

    // Turn 1: the deferred tool starts inactive, so it is absent from the
    // first request.
    assert!(
        !recorded[0].iter().any(|n| n == "browser"),
        "deferred tool is not active on the first request"
    );

    // Turn 2: activation hook fired after turn 1 → exactly one toolsAdded,
    // and the request carries browser.
    assert_eq!(
        added_count(&ctx.messages, "browser"),
        1,
        "activation produces exactly one toolsAdded declaration"
    );
    assert!(
        recorded[1].iter().any(|n| n == "browser"),
        "browser enters the active tools for the turn 2 request"
    );

    // Turn 3: unchanged active set → no repeated declaration; browser still
    // sent on the request.
    assert_eq!(
        added_count(&ctx.messages, "browser"),
        1,
        "unchanged active set produces no repeated toolsAdded"
    );
    assert!(
        recorded[2].iter().any(|n| n == "browser"),
        "browser stays active on the turn 3 request"
    );

    // Turn 4: deactivation hook fired after turn 3 → one toolsRemoved, and
    // browser is dropped from the request.
    assert_eq!(
        removed_count(&ctx.messages, "browser"),
        1,
        "deactivation produces exactly one toolsRemoved declaration"
    );
    assert!(
        !recorded[3].iter().any(|n| n == "browser"),
        "browser leaves the active tools after deactivation"
    );
}
