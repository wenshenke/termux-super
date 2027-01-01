//! Protocol adapters for the three supported wire protocols.
//!
//! Each adapter turns a provider-neutral [`ModelRequest`](agent_core::model::ModelRequest)
//! into a provider-specific JSON request body, and turns the provider's SSE
//! events back into the unified [`AssistantDelta`](agent_protocol::AssistantDelta)
//! stream. The HTTP driver in [`crate::client`] is protocol-agnostic.

pub mod anthropic;
pub mod openai_chat;
pub mod openai_responses;

use serde_json::Value;
use tokio::sync::mpsc::Sender;

use agent_core::model::{ModelError, ModelErrorKind, ModelRequest, ProviderApi, ResolvedModel};
use agent_protocol::AssistantDelta;

use crate::sse::SseEvent;
use crate::state::RunContent;

/// A built outgoing request. Protocol-specific auth headers are attached by
/// the HTTP driver based on [`ProviderApi`].
#[derive(Debug, Clone)]
pub struct BuiltRequest {
    pub url: String,
    pub body: Value,
}

/// Default base URL per protocol (design §5.2 / §5.5).
pub fn default_base_url(api: ProviderApi) -> &'static str {
    match api {
        ProviderApi::OpenAiChat | ProviderApi::OpenAiResponses => "https://api.openai.com/v1",
        ProviderApi::Anthropic => "https://api.anthropic.com",
    }
}

/// Join a base URL with a path, avoiding duplicate slashes.
pub fn join_url(base: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    let path = path.strip_prefix('/').unwrap_or(path);
    format!("{base}/{path}")
}

/// Build a `data:` URL for inline image payloads.
pub fn data_url(mime_type: &str, data_base64: &str) -> String {
    format!("data:{mime_type};base64,{data_base64}")
}

/// Map a [`ThinkingLevel`](agent_protocol::ThinkingLevel) onto the provider
/// effort string; [`None`] means the parameter must be omitted entirely.
pub fn effort(level: agent_protocol::ThinkingLevel) -> Option<&'static str> {
    match level {
        agent_protocol::ThinkingLevel::Off => None,
        agent_protocol::ThinkingLevel::Low => Some("low"),
        agent_protocol::ThinkingLevel::Medium => Some("medium"),
        agent_protocol::ThinkingLevel::High => Some("high"),
    }
}

// ---- small JSON value helpers ------------------------------------------------

pub(crate) fn get_str(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

pub(crate) fn get_u64(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(|v| v.as_u64()).unwrap_or(0)
}

pub(crate) fn pointer_str(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

pub(crate) fn pointer_u64(value: &Value, pointer: &str) -> u64 {
    value.pointer(pointer).and_then(|v| v.as_u64()).unwrap_or(0)
}

/// Build the provider request body and URL for the selected protocol.
pub fn build_request(
    model: &ResolvedModel,
    request: &ModelRequest,
) -> Result<BuiltRequest, ModelError> {
    match model.api {
        ProviderApi::OpenAiChat => Ok(openai_chat::build(model, request)),
        ProviderApi::OpenAiResponses => Ok(openai_responses::build(model, request)),
        ProviderApi::Anthropic => Ok(anthropic::build(model, request)),
    }
}

/// Process one parsed SSE event, mutating `state` and forwarding deltas.
pub async fn process_event(
    state: &mut RunContent,
    api: ProviderApi,
    event: &SseEvent,
    tx: &Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    let value = event
        .parse_json()
        .map_err(|e| ModelError::new(ModelErrorKind::Parse, e))?;
    match api {
        ProviderApi::OpenAiChat => openai_chat::process(state, &value, tx).await,
        ProviderApi::OpenAiResponses => openai_responses::process(state, &value, tx).await,
        ProviderApi::Anthropic => anthropic::process(state, &value, tx).await,
    }
}
