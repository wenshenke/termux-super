//! Shared test doubles for the ext-files-ui integration tests.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use agent_core::file_queue::FileMutationQueue;
use agent_core::hooks::EventSink;
use agent_core::tools::{BashSettings, ToolContext, UpdateEmitter};
use agent_protocol::{AgentEventPayload, AgentMessage};
use async_trait::async_trait;
use bridge_api::{BridgeError, OutputCallback, ShellOutput, ShellRequest, ShellRunner};
use extension_host::services::{HostServices, UiPromptRegistry};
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

/// Event sink that drops every payload.
pub struct NoopEventSink;

impl EventSink for NoopEventSink {
    fn emit(&self, _payload: AgentEventPayload) {}
}

/// Build a minimal host service bundle for tests.
pub fn test_services() -> HostServices {
    HostServices {
        shell: Arc::new(MockShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        events: Arc::new(NoopEventSink),
        custom_message_sink: Arc::new(|_msg: AgentMessage| {}),
        on_active_tools_changed: Arc::new(|_names: &[String]| {}),
        prompt_template_resolver: Arc::new(|_name, _args| None),
        ui_prompts: Arc::new(UiPromptRegistry::new()),
        ui_attached: Arc::new(AtomicBool::new(true)),
    }
}

/// Build a minimal tool context for tests.
pub fn test_context() -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        cwd: "/tmp".to_string(),
        cancel: CancellationToken::new(),
        shell: Arc::new(MockShellRunner),
        file_queue: Arc::new(FileMutationQueue::new()),
        updates: UpdateEmitter::noop(),
        cwd_setter: Arc::new(|_| {}),
        supports_images: false,
        bash: BashSettings::default(),
    }
}
