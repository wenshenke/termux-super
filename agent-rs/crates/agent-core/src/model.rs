//! Model access abstraction. `agent-core` never depends on an HTTP library:
//! providers implement [`ModelClient`], and the assembly layer injects one
//! through [`AgentLoopConfig`](crate::AgentLoopConfig).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use agent_protocol::{AssistantDelta, LlmMessage, LlmTool, ThinkingLevel};

/// Wire protocol of a model endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderApi {
    #[serde(rename = "openai-chat")]
    OpenAiChat,
    #[serde(rename = "openai-responses")]
    OpenAiResponses,
    #[serde(rename = "anthropic")]
    Anthropic,
}

impl ProviderApi {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiChat => "openai-chat",
            Self::OpenAiResponses => "openai-responses",
            Self::Anthropic => "anthropic",
        }
    }
}

/// Everything a provider adapter needs to call one model endpoint. Resolved
/// fresh before every request so rotating keys / edited `models.json` take
/// effect without restarting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedModel {
    /// Provider instance name from `models.json` / `auth.json` (e.g. `openai`, `deepseek`).
    pub provider: String,
    pub model_id: String,
    pub api: ProviderApi,
    pub base_url: String,
    pub api_key: String,
    /// Extra HTTP headers (e.g. for gateways needing custom auth headers).
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    pub context_window: u32,
    pub max_tokens: u32,
    pub supports_images: bool,
    pub supports_reasoning: bool,
}

/// Static description of a configured model (for the model picker).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub provider: String,
    pub model_id: String,
    pub api: ProviderApi,
    pub display_name: Option<String>,
    pub context_window: u32,
    pub max_tokens: u32,
    pub supports_images: bool,
    pub supports_reasoning: bool,
}

/// Resolves a `(provider, model_id)` pair into a concrete endpoint + credential.
#[async_trait]
pub trait ModelResolver: Send + Sync {
    async fn resolve(&self, provider: &str, model_id: &str) -> Result<ResolvedModel, ModelError>;
    /// All configured models, in the order they should be offered to the user.
    fn list_models(&self) -> Vec<ModelInfo>;
    /// Resolve the default model when none was explicitly chosen.
    async fn resolve_default(&self) -> Result<ResolvedModel, ModelError> {
        let first = self
            .list_models()
            .into_iter()
            .next()
            .ok_or_else(|| ModelError::config("no model configured"))?;
        self.resolve(&first.provider, &first.model_id).await
    }
}

/// One streaming request to a model.
#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub model: ResolvedModel,
    /// System prompt (already composed from base instructions, active tools, skills...).
    pub system_prompt: Option<String>,
    /// Provider-neutral conversation (output of `convert_to_llm`).
    pub messages: Vec<LlmMessage>,
    /// Full active tool schema list for this request.
    pub tools: Vec<LlmTool>,
    pub max_tokens: Option<u32>,
    pub thinking_level: ThinkingLevel,
    pub cancel: CancellationToken,
}

/// Stream of [`AssistantDelta`]s. The last item is always `Done` or `Error`.
pub type ModelStream = mpsc::Receiver<AssistantDelta>;

/// A protocol adapter. Implementations live in `model-providers`; tests use
/// scripted mocks.
#[async_trait]
pub trait ModelClient: Send + Sync {
    /// Start a streaming completion. Returns immediately with the channel; the
    /// adapter drives the HTTP stream in the background (or inline) and sends
    /// deltas into the channel. Errors before the stream starts (bad request,
    /// auth failure, connection failure after retries) are returned as `Err`.
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError>;
}

/// Category of a model layer error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelErrorKind {
    Network,
    Timeout,
    RateLimit,
    Auth,
    BadRequest,
    Server,
    Parse,
    Cancelled,
    Config,
    Other,
}

/// Error produced by a model adapter or resolver.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelError {
    pub kind: ModelErrorKind,
    pub message: String,
    /// Whether retrying the same request (after backoff) may succeed.
    pub retryable: bool,
}

impl ModelError {
    pub fn new(kind: ModelErrorKind, message: impl Into<String>) -> Self {
        let retryable = matches!(
            kind,
            ModelErrorKind::Network
                | ModelErrorKind::Timeout
                | ModelErrorKind::RateLimit
                | ModelErrorKind::Server
        );
        Self {
            kind,
            message: message.into(),
            retryable,
        }
    }

    pub fn config(message: impl Into<String>) -> Self {
        Self::new(ModelErrorKind::Config, message)
    }

    pub fn cancelled() -> Self {
        Self::new(ModelErrorKind::Cancelled, "request cancelled").with_retryable(false)
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for ModelError {}
