//! Shared test doubles for extension-host tests.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::Mutex;

use agent_core::file_queue::FileMutationQueue;
use agent_core::hooks::EventSink;
use agent_core::tools::{
    BashSettings, Tool, ToolContext, ToolInvocation, ToolRegistry, UpdateEmitter,
};
use agent_protocol::{AgentEventPayload, ToolDeclaration, ToolExposure, ToolResultPayload};
use async_trait::async_trait;
use bridge_api::{BridgeError, OutputCallback, ShellOutput, ShellRequest, ShellRunner};
use extension_host::services::{HostServices, UiPromptRegistry};
use std::sync::atomic::AtomicBool;
use tokio_util::sync::CancellationToken;

/// Shell runner that succeeds without running anything.
pub struct MockShellRunner;

#[async_trait]
impl ShellRunner for MockShellRunner {
    async fn run(
        &self,
        _request: ShellRequest,
        _on_output: OutputCallback,
    ) -> Result<ShellOutput, BridgeError> {
        Ok(ShellOutput {
            exit_code: 0,
            success: true,
            timed_out: false,
            cancelled: false,
            wall_time_ms: 0,
            shell_exited_after_ms: None,
            background_warning: None,
        })
    }
}

/// Event sink collecting every payload for assertions.
#[derive(Default)]
pub struct MockEventSink {
    pub events: Arc<Mutex<Vec<AgentEventPayload>>>,
}

impl MockEventSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn recorded(&self) -> Vec<AgentEventPayload> {
        self.events.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl EventSink for MockEventSink {
    fn emit(&self, payload: AgentEventPayload) {
        self.events.lock().expect("sink lock").push(payload);
    }
}

/// Build a minimal tool context usable in tests.
pub fn test_tool_context(shell: Arc<dyn ShellRunner>) -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        cwd: "/tmp".to_string(),
        cancel: CancellationToken::new(),
        shell,
        file_queue: Arc::new(FileMutationQueue::new()),
        updates: UpdateEmitter::noop(),
        cwd_setter: Arc::new(|_| {}),
        supports_images: false,
        bash: BashSettings::default(),
    }
}

/// A no-op tool used to populate test registries.
pub struct StubTool {
    decl: ToolDeclaration,
}

impl StubTool {
    pub fn new(decl: ToolDeclaration) -> Self {
        Self { decl }
    }

    pub fn declaration(name: &str, exposure: ToolExposure, description: &str) -> ToolDeclaration {
        ToolDeclaration {
            name: name.to_string(),
            label: name.to_string(),
            description: description.to_string(),
            prompt_snippet: None,
            prompt_guidelines: Vec::new(),
            parameters: serde_json::json!({"type": "object"}),
            exposure,
            default_active: exposure == ToolExposure::Core,
            execution_mode: agent_protocol::ExecutionMode::Parallel,
            source: Some("test".to_string()),
        }
    }
}

#[async_trait]
impl Tool for StubTool {
    fn declaration(&self) -> ToolDeclaration {
        self.decl.clone()
    }

    async fn execute(&self, _invocation: ToolInvocation, _ctx: &ToolContext) -> ToolResultPayload {
        ToolResultPayload::text("stub", None)
    }
}

/// Register a stub tool and return its name.
pub fn register_stub(
    registry: &mut ToolRegistry,
    name: &str,
    exposure: ToolExposure,
    description: &str,
) {
    let tool = Arc::new(StubTool::new(StubTool::declaration(
        name,
        exposure,
        description,
    )));
    registry.register(tool).expect("register stub tool");
}

/// Build a host service bundle with no-op sinks and an attached UI.
pub fn test_services() -> HostServices {
    HostServices {
        shell: Arc::new(MockShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        events: Arc::new(MockEventSink::new()),
        custom_message_sink: Arc::new(|_| {}),
        on_active_tools_changed: Arc::new(|_| {}),
        prompt_template_resolver: Arc::new(|_name, _args| None),
        ui_prompts: Arc::new(UiPromptRegistry::new()),
        ui_attached: Arc::new(AtomicBool::new(true)),
    }
}

/// Re-export the mock sink for assertions from other tests.
pub type TestSink = MockEventSink;
