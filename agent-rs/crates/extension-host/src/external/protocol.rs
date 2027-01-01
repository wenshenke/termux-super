//! JSON-RPC 2.0 over stdio line protocol for external subprocess extensions
//! (design 6.2.3).
//!
//! Wire shape (one JSON object per line, stdout carries protocol lines only;
//! stderr is redirected to the extension log file):
//!
//! ```text
//! host -> child   initialize   { id, method, params: { hostVersion, protocol, sessionCwd } }
//! child -> host   result      { tools, commands, events }
//! host -> child   tool_call    { id, method, params: { toolName, arguments, cwd } }
//! child -> host   tool_update  notification { method, params: { callId, toolName, partial } }
//! child -> host   result      { content, details, isError, terminate }
//! host -> child   cancel       notification { method, params: { callId } }
//! host -> child   shutdown     notification { method }
//! host -> child   event        notification { method, params: { event, payload } }
//! ```

use agent_protocol::{
    ExecutionMode, ToolDeclaration, ToolExposure, ToolResultContent, ToolResultPayload,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Request / notification coming from the subprocess.
#[derive(Debug, Deserialize)]
pub struct IncomingMessage {
    pub id: Option<Value>,
    pub method: Option<String>,
    pub result: Option<Value>,
    pub error: Option<Value>,
    pub params: Option<Value>,
}

/// Outgoing JSON-RPC request.
#[derive(Debug, Serialize)]
pub struct OutRequest<T> {
    pub jsonrpc: &'static str,
    pub id: Value,
    pub method: String,
    pub params: T,
}

/// Outgoing JSON-RPC notification (no `id`).
#[derive(Debug, Serialize)]
pub struct OutNotification<T> {
    pub jsonrpc: &'static str,
    pub method: String,
    pub params: T,
}

/// Tool declaration advertised by an external extension.
#[derive(Debug, Deserialize)]
pub struct ExternalToolDecl {
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    #[serde(default, rename = "promptSnippet")]
    pub prompt_snippet: Option<String>,
    #[serde(default, rename = "promptGuidelines")]
    pub prompt_guidelines: Vec<String>,
    pub parameters: Option<Value>,
    pub exposure: Option<ToolExposure>,
    #[serde(default, rename = "defaultActive")]
    pub default_active: Option<bool>,
    #[serde(default, rename = "executionMode")]
    pub execution_mode: Option<ExecutionMode>,
}

impl ExternalToolDecl {
    /// Convert into the kernel [`ToolDeclaration`], tagging the source extension.
    pub fn into_declaration(self, source: &str) -> ToolDeclaration {
        ToolDeclaration {
            name: self.name.clone(),
            label: self.label.unwrap_or_else(|| self.name.clone()),
            description: self.description.unwrap_or_default(),
            prompt_snippet: self.prompt_snippet,
            prompt_guidelines: self.prompt_guidelines,
            parameters: self
                .parameters
                .unwrap_or_else(|| Value::Object(Default::default())),
            exposure: self.exposure.unwrap_or(ToolExposure::Deferred),
            default_active: self.default_active.unwrap_or(false),
            execution_mode: self.execution_mode.unwrap_or_default(),
            source: Some(source.to_string()),
        }
    }
}

/// Slash command advertised by an external extension.
#[derive(Debug, Deserialize)]
pub struct ExternalCommandDecl {
    pub name: String,
    pub description: Option<String>,
    #[serde(default, rename = "argsHint")]
    pub args_hint: Option<String>,
}

/// Payload of the `initialize` response.
#[derive(Debug, Deserialize)]
pub struct InitializeResult {
    #[serde(default)]
    pub tools: Vec<ExternalToolDecl>,
    #[serde(default)]
    pub commands: Vec<ExternalCommandDecl>,
    #[serde(default)]
    pub events: Vec<String>,
}

/// Payload of a `tool_call` response.
#[derive(Debug, Deserialize)]
pub struct ToolCallResult {
    #[serde(default)]
    pub content: Vec<ToolResultContent>,
    pub details: Option<Value>,
    #[serde(default, rename = "isError")]
    pub is_error: bool,
    #[serde(default)]
    pub terminate: bool,
}

impl From<ToolCallResult> for ToolResultPayload {
    fn from(value: ToolCallResult) -> Self {
        Self {
            content: value.content,
            details: value.details,
            is_error: value.is_error,
            terminate: value.terminate,
        }
    }
}

/// `tool_update` notification params.
#[derive(Debug, Deserialize)]
pub struct ToolUpdateParams {
    #[serde(default, rename = "callId")]
    pub call_id: String,
    #[serde(default, rename = "toolName")]
    pub tool_name: Option<String>,
    pub partial: Value,
}

/// Manifest read from `<root>/<dir>/extension.json`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionManifest {
    pub name: String,
    /// Either a script path string, or a `{ command, args }` object.
    #[serde(default)]
    pub entry: Option<EntrySpec>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_restarts")]
    pub max_restarts: u32,
    #[serde(default = "default_backoff_ms")]
    pub restart_backoff_ms: u64,
    #[serde(default)]
    pub env: serde_json::Map<String, Value>,
}

fn default_timeout_ms() -> u64 {
    15_000
}
fn default_max_restarts() -> u32 {
    3
}
fn default_backoff_ms() -> u64 {
    500
}

/// Entry point: script path, or explicit command + args.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum EntrySpec {
    Script(String),
    Command {
        command: String,
        #[serde(default)]
        args: Option<Vec<String>>,
    },
}
