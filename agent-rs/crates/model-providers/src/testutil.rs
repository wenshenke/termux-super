//! Shared helpers for `#[cfg(test)]` only.

use std::collections::BTreeMap;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use agent_core::model::{ModelRequest, ProviderApi, ResolvedModel};
use agent_protocol::{AssistantDelta, ThinkingLevel};

use crate::adapters::build_request;
use crate::config::{ModelDefinition, ProviderDefinition, ProviderOptions, ProviderRegistry};
use crate::sse::SseEvent;

/// Deterministic xorshift PRNG so chunk slicing is reproducible across runs.
pub(crate) struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn chunk_size(&mut self) -> usize {
        1 + (self.next() % 7) as usize
    }
}

/// Feed a raw SSE body into the parser in deterministic 1..=7 byte chunks.
pub fn parse_sse(body: &str, seed: u64) -> Vec<SseEvent> {
    let mut parser = crate::sse::SseParser::new();
    let mut rng = Rng::new(seed);
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut events = Vec::new();
    while i < bytes.len() {
        let take = rng.chunk_size().min(bytes.len() - i);
        events.extend(parser.push_bytes(&bytes[i..i + take]));
        i += take;
    }
    events.extend(parser.finish());
    events
}

/// A minimal resolved model for tests, pointed at a loopback/never-called URL.
pub fn test_model(api: ProviderApi) -> ResolvedModel {
    ResolvedModel {
        provider: "test-provider".to_string(),
        model_id: "test-model".to_string(),
        api,
        base_url: "http://127.0.0.1:1".to_string(),
        api_key: "test-secret".to_string(),
        headers: Vec::new(),
        context_window: 32000,
        max_tokens: 4096,
        supports_images: true,
        supports_reasoning: true,
    }
}

/// Build a model request with the given neutral messages and tools.
pub fn test_request(
    model: &ResolvedModel,
    messages: Vec<agent_protocol::LlmMessage>,
    tools: Vec<agent_protocol::LlmTool>,
    thinking_level: ThinkingLevel,
) -> ModelRequest {
    ModelRequest {
        model: model.clone(),
        system_prompt: Some("system instructions".to_string()),
        messages,
        tools,
        max_tokens: None,
        thinking_level,
        cancel: CancellationToken::new(),
    }
}

/// Collect all deltas emitted while processing the given events.
pub async fn collect_deltas(
    api: ProviderApi,
    events: Vec<SseEvent>,
) -> Result<(crate::state::RunContent, Vec<AssistantDelta>), String> {
    let mut state = crate::state::RunContent::new();
    let (tx, mut rx) = mpsc::channel::<AssistantDelta>(64);
    for event in events {
        crate::adapters::process_event(&mut state, api, &event, &tx)
            .await
            .map_err(|e| e.message)?;
    }
    drop(tx);
    let mut deltas = Vec::new();
    while let Some(delta) = rx.recv().await {
        deltas.push(delta);
    }
    Ok((state, deltas))
}

/// Build the request body for a model/request pair (adapter-level test).
pub fn body_for(
    model: &ResolvedModel,
    request: &ModelRequest,
) -> Result<(String, serde_json::Value), String> {
    let built = build_request(model, request).map_err(|e| e.message)?;
    Ok((built.url, built.body))
}

/// A registry with one provider and one model, no real credentials.
pub fn test_registry(api: ProviderApi) -> ProviderRegistry {
    let providers = vec![ProviderDefinition {
        name: "test-provider".to_string(),
        api,
        base_url: None,
        headers: Vec::new(),
        models: vec![ModelDefinition {
            id: "test-model".to_string(),
            display_name: Some("Test Model".to_string()),
            context_window: 32000,
            max_tokens: 4096,
            supports_images: true,
            supports_reasoning: true,
        }],
    }];
    let mut credentials = BTreeMap::new();
    credentials.insert("test-provider".to_string(), "test-secret".to_string());
    ProviderRegistry::new(providers, credentials, ProviderOptions::default())
}
