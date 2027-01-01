//! Runtime configuration DTOs and the provider registry.
//!
//! The assembly layer (`agent-runtime`) reads `models.json` / `auth.json` from
//! the session store and converts them into [`ProviderDefinition`]s and a
//! `BTreeMap<provider, api_key>`, then constructs a [`ProviderRegistry`]. The
//! kernel depends only on the frozen [`ModelResolver`] trait, so this module
//! never leaks into `agent-core`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use agent_core::model::{
    ModelError, ModelErrorKind, ModelInfo, ModelResolver, ProviderApi, ResolvedModel,
};

use super::adapters::default_base_url;

/// One configured provider instance (may point at a self-hosted OpenAI-compatible
/// gateway via a custom `base_url`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderDefinition {
    /// Provider instance name referenced by sessions and the model picker.
    pub name: String,
    /// Wire protocol this endpoint speaks.
    pub api: ProviderApi,
    /// Optional custom endpoint. When omitted, the protocol default is used.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Extra HTTP headers (gateway-specific auth headers, tenant ids, ...).
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// Models offered by this provider.
    pub models: Vec<ModelDefinition>,
}

/// Static description of one configured model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelDefinition {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub context_window: u32,
    pub max_tokens: u32,
    #[serde(default)]
    pub supports_images: bool,
    #[serde(default)]
    pub supports_reasoning: bool,
}

/// Transport-level options for the HTTP client and retry policy.
#[derive(Debug, Clone)]
pub struct ProviderOptions {
    /// Extra root CA PEM file (e.g. Termux `$PREFIX/etc/tls/cert.pem`). Each
    /// PEM block in the file is added as a trusted root.
    pub tls_extra_ca_file: Option<PathBuf>,
    /// Outbound proxy (`http://`, `https://` or `socks5://`). When `None`,
    /// environment proxy variables are honored by reqwest.
    pub proxy: Option<String>,
    /// TCP connect timeout.
    pub connect_timeout: Duration,
    /// Time to wait for the response headers after sending the request.
    pub header_timeout: Duration,
    /// Max time with no SSE bytes arriving before the stream is considered dead.
    pub idle_timeout: Duration,
    /// Max retries for connect-level failures and retryable statuses.
    pub max_retries: u32,
    /// Exponential backoff base delay.
    pub backoff_base: Duration,
    /// Backoff delay upper bound.
    pub backoff_max: Duration,
}

impl Default for ProviderOptions {
    fn default() -> Self {
        Self {
            tls_extra_ca_file: None,
            proxy: None,
            connect_timeout: Duration::from_secs(30),
            header_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(180),
            max_retries: 4,
            backoff_base: Duration::from_secs(2),
            backoff_max: Duration::from_secs(30),
        }
    }
}

/// Registry of configured providers and their credentials. Implements both
/// [`ModelResolver`] and (in [`super::client`]) [`ModelClient`].
pub struct ProviderRegistry {
    pub(crate) providers: Vec<ProviderDefinition>,
    /// `provider name -> api key`. Real secrets live here only in memory; they
    /// are never written to logs, the bash environment or session files.
    pub(crate) credentials: BTreeMap<String, String>,
    pub(crate) options: ProviderOptions,
    /// Shared reqwest client, built lazily on first use.
    pub(crate) client: OnceLock<reqwest::Client>,
}

impl ProviderRegistry {
    /// Construct a registry.
    ///
    /// * `providers` — configured providers and models;
    /// * `credentials` — provider name to API key;
    /// * `options` — transport / retry options (defaults when omitted via
    ///   [`ProviderOptions::default`]).
    pub fn new(
        providers: Vec<ProviderDefinition>,
        credentials: BTreeMap<String, String>,
        options: ProviderOptions,
    ) -> Self {
        Self {
            providers,
            credentials,
            options,
            client: OnceLock::new(),
        }
    }

    pub fn options(&self) -> &ProviderOptions {
        &self.options
    }

    fn find_provider(&self, name: &str) -> Result<&ProviderDefinition, ModelError> {
        self.providers
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| ModelError::config(format!("unknown provider: {name}")))
    }
}

#[async_trait::async_trait]
impl ModelResolver for ProviderRegistry {
    async fn resolve(&self, provider: &str, model_id: &str) -> Result<ResolvedModel, ModelError> {
        let def = self.find_provider(provider)?;
        let model = def
            .models
            .iter()
            .find(|m| m.id == model_id)
            .ok_or_else(|| {
                ModelError::config(format!(
                    "unknown model `{model_id}` for provider `{provider}`"
                ))
            })?;

        let base_url = def
            .base_url
            .clone()
            .unwrap_or_else(|| default_base_url(def.api).to_string());
        let api_key = self.credentials.get(&def.name).cloned().unwrap_or_default();

        Ok(ResolvedModel {
            provider: def.name.clone(),
            model_id: model.id.clone(),
            api: def.api,
            base_url,
            api_key,
            headers: def.headers.clone(),
            context_window: model.context_window,
            max_tokens: model.max_tokens,
            supports_images: model.supports_images,
            supports_reasoning: model.supports_reasoning,
        })
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        self.providers
            .iter()
            .flat_map(|p| {
                p.models.iter().map(|m| ModelInfo {
                    provider: p.name.clone(),
                    model_id: m.id.clone(),
                    api: p.api,
                    display_name: m.display_name.clone(),
                    context_window: m.context_window,
                    max_tokens: m.max_tokens,
                    supports_images: m.supports_images,
                    supports_reasoning: m.supports_reasoning,
                })
            })
            .collect()
    }
}

/// Validate that a configured provider definition is internally consistent
/// (used by the assembly layer before persisting).
pub fn validate(def: &ProviderDefinition) -> Result<(), ModelError> {
    if def.name.trim().is_empty() {
        return Err(ModelError::new(
            ModelErrorKind::Config,
            "provider name is empty",
        ));
    }
    if def.models.is_empty() {
        return Err(ModelError::config(format!(
            "provider `{}` has no models",
            def.name
        )));
    }
    for model in &def.models {
        if model.id.trim().is_empty() {
            return Err(ModelError::config(format!(
                "provider `{}` has a model with an empty id",
                def.name
            )));
        }
    }
    Ok(())
}
