//! Fallback model backend used when no provider / model is configured.
//!
//! The resolver reports that no model is configured; the client refuses to
//! stream. This keeps the runtime and UI alive without panicking, and any
//! actual model turn comes back as a structured `ModelError::config` that the
//! dispatcher surfaces as a UI notice.

use std::sync::Arc;

use agent_core::model::{
    ModelClient, ModelError, ModelInfo, ModelRequest, ModelResolver, ModelStream, ResolvedModel,
};
use agent_runtime::ModelsBackend;
use async_trait::async_trait;

const NO_MODEL_MESSAGE: &str = "未配置可用模型：请在设置中配置模型供应商与 API Key 后再发送对话。";

/// Resolver that has no configured models.
pub struct FailingResolver;

#[async_trait]
impl ModelResolver for FailingResolver {
    async fn resolve(&self, _provider: &str, _model_id: &str) -> Result<ResolvedModel, ModelError> {
        Err(ModelError::config(NO_MODEL_MESSAGE))
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        Vec::new()
    }
}

/// Client that refuses to start a stream.
pub struct FailingClient;

#[async_trait]
impl ModelClient for FailingClient {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        Err(ModelError::config(NO_MODEL_MESSAGE))
    }
}

/// Build a backend that always reports "no model configured".
pub fn fallback_backend() -> ModelsBackend {
    ModelsBackend::new(Arc::new(FailingClient), Arc::new(FailingResolver))
}
