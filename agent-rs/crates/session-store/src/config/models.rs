//! `models.json` schema (design 5.6): custom providers, base URLs, model
//! metadata and optional pricing.

use serde::{Deserialize, Serialize};

/// Protocol spoken by a provider endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiProtocol {
    /// OpenAI Chat Completions (`/chat/completions`).
    #[serde(rename = "openai-chat")]
    OpenAiChat,
    /// OpenAI Responses API.
    #[serde(rename = "openai-responses")]
    OpenAiResponses,
    /// Anthropic Messages API.
    #[serde(rename = "anthropic")]
    Anthropic,
}

/// Per-token pricing (USD per 1M tokens), optional on both sides.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Pricing {
    /// Price per 1M input tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_per_mtok: Option<f64>,
    /// Price per 1M output tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_per_mtok: Option<f64>,
}

/// One model advertised by a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelInfo {
    /// Model id sent to the provider.
    pub id: String,
    /// Human friendly display name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Context window size in tokens.
    pub context_window: u32,
    /// Max output tokens per request.
    pub max_tokens: u32,
    /// Whether image input is supported.
    pub supports_images: bool,
    /// Whether reasoning / thinking blocks are supported.
    pub supports_reasoning: bool,
    /// Optional pricing for cost estimation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
}

impl Default for ModelInfo {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: None,
            context_window: 8_192,
            max_tokens: 2_048,
            supports_images: false,
            supports_reasoning: false,
            pricing: None,
        }
    }
}

/// A configured provider endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderConfig {
    /// Provider name (the key used in `auth.json`).
    pub name: String,
    /// Wire protocol.
    pub api: ApiProtocol,
    /// Optional custom base URL (empty for the provider's official endpoint).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Models advertised by this provider.
    pub models: Vec<ModelInfo>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            api: ApiProtocol::OpenAiChat,
            base_url: None,
            models: Vec::new(),
        }
    }
}

/// Full `models.json` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelsConfig {
    pub providers: Vec<ProviderConfig>,
}

impl ModelsConfig {
    /// Look up a provider by name.
    pub fn provider(&self, name: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|p| p.name == name)
    }

    /// Look up a model by provider name and model id.
    pub fn model(&self, provider: &str, model_id: &str) -> Option<&ModelInfo> {
        self.provider(provider)?
            .models
            .iter()
            .find(|m| m.id == model_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_is_default() {
        let cfg: ModelsConfig = serde_json::from_str("{}").unwrap();
        assert!(cfg.providers.is_empty());
    }

    #[test]
    fn roundtrip_full_provider() {
        let raw = r#"{
            "providers": [{
                "name": "deepseek",
                "api": "openai-chat",
                "baseUrl": "https://api.example.com/v1",
                "models": [{
                    "id": "deepseek-chat",
                    "name": "DeepSeek Chat",
                    "contextWindow": 65536,
                    "maxTokens": 8192,
                    "supportsImages": false,
                    "supportsReasoning": true,
                    "pricing": { "inputPerMtok": 0.27, "outputPerMtok": 1.10 }
                }]
            }]
        }"#;
        let cfg: ModelsConfig = serde_json::from_str(raw).unwrap();
        let p = cfg.provider("deepseek").unwrap();
        assert_eq!(p.api, ApiProtocol::OpenAiChat);
        let m = cfg.model("deepseek", "deepseek-chat").unwrap();
        assert_eq!(m.context_window, 65_536);
        assert!(m.supports_reasoning);
        assert!((m.pricing.unwrap().input_per_mtok.unwrap() - 0.27).abs() < f64::EPSILON);

        let v = serde_json::to_value(&cfg).unwrap();
        assert!(v["providers"][0].get("baseUrl").is_some());
    }
}
