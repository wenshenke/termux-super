//! Model backend assembly: maps the session-store config DTOs onto the
//! model-providers registry and exposes a resolver + client to the runtime.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_core::model::{ModelClient, ModelResolver};
use model_providers::{ModelDefinition, ProviderDefinition, ProviderOptions, ProviderRegistry};
use session_store::config::{ApiProtocol, ConfigStore};

use crate::error::RuntimeError;

/// Shared model backend handed to the kernel loop.
///
/// Both halves are typically the same [`ProviderRegistry`] wrapped in an `Arc`,
/// but tests may inject a scripted mock client alongside a mock resolver.
#[derive(Clone)]
pub struct ModelsBackend {
    /// Streaming client used for every model turn (and summary calls).
    pub client: Arc<dyn ModelClient>,
    /// Resolves provider/model ids into a [`ResolvedModel`] endpoint.
    pub resolver: Arc<dyn ModelResolver>,
}

impl ModelsBackend {
    /// Build a backend from an already-prepared resolver/client pair (tests).
    pub fn new(client: Arc<dyn ModelClient>, resolver: Arc<dyn ModelResolver>) -> Self {
        Self { client, resolver }
    }
}

fn map_api(api: ApiProtocol) -> agent_core::model::ProviderApi {
    match api {
        ApiProtocol::OpenAiChat => agent_core::model::ProviderApi::OpenAiChat,
        ApiProtocol::OpenAiResponses => agent_core::model::ProviderApi::OpenAiResponses,
        ApiProtocol::Anthropic => agent_core::model::ProviderApi::Anthropic,
    }
}

/// Construct a [`ModelsBackend`] from `models.json` + `auth.json` held by the
/// config store. Transport options (`tls_extra_ca_file`, `proxy`, timeouts)
/// currently use the model-providers defaults; the session-store settings
/// schema does not yet carry those fields.
pub fn registry_from_config(store: &ConfigStore) -> Result<ModelsBackend, RuntimeError> {
    let mut definitions: Vec<ProviderDefinition> = Vec::new();
    let mut credentials: BTreeMap<String, String> = BTreeMap::new();

    for provider in store.models().providers.iter() {
        let models = provider
            .models
            .iter()
            .map(|m| ModelDefinition {
                id: m.id.clone(),
                display_name: m.name.clone(),
                context_window: m.context_window,
                max_tokens: m.max_tokens,
                supports_images: m.supports_images,
                supports_reasoning: m.supports_reasoning,
            })
            .collect();

        definitions.push(ProviderDefinition {
            name: provider.name.clone(),
            api: map_api(provider.api),
            base_url: provider.base_url.clone(),
            headers: Vec::new(),
            models,
        });

        if let Some(key) = store.auth().get(&provider.name) {
            credentials.insert(provider.name.clone(), key);
        }
    }

    let registry = Arc::new(ProviderRegistry::new(
        definitions,
        credentials,
        ProviderOptions::default(),
    ));

    Ok(ModelsBackend {
        client: registry.clone() as Arc<dyn ModelClient>,
        resolver: registry.clone() as Arc<dyn ModelResolver>,
    })
}
