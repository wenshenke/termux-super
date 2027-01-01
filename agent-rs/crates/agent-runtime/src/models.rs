//! Model backend assembly: maps the session-store config DTOs onto the
//! model-providers registry and exposes a resolver + client to the runtime.

use std::collections::BTreeMap;
use std::path::PathBuf;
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
    /// The concrete registry when the backend was assembled from config.
    ///
    /// Exposed so transport options (proxy / extra CA) can be inspected by
    /// tests and reload paths; mocks construct the backend without one.
    #[allow(dead_code)]
    pub registry: Option<Arc<ProviderRegistry>>,
}

impl ModelsBackend {
    /// Build a backend from an already-prepared resolver/client pair (tests).
    pub fn new(client: Arc<dyn ModelClient>, resolver: Arc<dyn ModelResolver>) -> Self {
        Self {
            client,
            resolver,
            registry: None,
        }
    }
}

fn map_api(api: ApiProtocol) -> agent_core::model::ProviderApi {
    match api {
        ApiProtocol::OpenAiChat => agent_core::model::ProviderApi::OpenAiChat,
        ApiProtocol::OpenAiResponses => agent_core::model::ProviderApi::OpenAiResponses,
        ApiProtocol::Anthropic => agent_core::model::ProviderApi::Anthropic,
    }
}

/// Read `models.json` straight off disk as raw JSON.
///
/// The typed session-store DTO (`ProviderConfig`) currently has no
/// `headers` / `proxy` / TLS fields and no serde passthrough, so those keys
/// are dropped when the store parses the document. Reading the raw document
/// here preserves them until the session-store schema gains explicit fields;
/// missing or malformed files degrade to an empty object, matching the
/// store's own reload behaviour.
fn read_raw_models(store: &ConfigStore) -> serde_json::Value {
    let path = store.paths().models_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return serde_json::json!({});
    };
    serde_json::from_str::<serde_json::Value>(text.trim()).unwrap_or_else(|_| serde_json::json!({}))
}

/// Find the raw provider object matching `name`, if present.
fn raw_provider<'a>(raw: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    raw.get("providers")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(serde_json::Value::as_str) == Some(name))
}

/// Extract a `{ "Header": "value" }` object into the provider header list.
fn extract_headers(provider: &serde_json::Value) -> Vec<(String, String)> {
    let Some(obj) = provider
        .get("headers")
        .and_then(serde_json::Value::as_object)
    else {
        return Vec::new();
    };
    obj.iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect()
}

/// Read the first non-empty string among the accepted wire keys.
fn extract_string(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = value.get(*key).and_then(serde_json::Value::as_str) {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Accepted wire keys for the extra root CA file (snake/camel/spelling variants).
const CA_FILE_KEYS: &[&str] = &[
    "tlsExtraCaFile",
    "tls_extra_ca_file",
    "tlsExtraCa",
    "tls_extra_ca",
];
/// Accepted wire keys for the outbound proxy URL.
const PROXY_KEYS: &[&str] = &["proxy", "httpProxy"];

/// Assemble registry-level transport options from the raw models document.
///
/// Proxy / CA are registry-wide in `model-providers`; top-level document
/// values win, per-provider values fill the rest.
fn extract_options(
    raw: &serde_json::Value,
    providers: &[session_store::config::ProviderConfig],
) -> ProviderOptions {
    let mut options = ProviderOptions::default();

    if let Some(proxy) = extract_string(raw, PROXY_KEYS) {
        options.proxy = Some(proxy);
    }
    if let Some(ca) = extract_string(raw, CA_FILE_KEYS) {
        options.tls_extra_ca_file = Some(PathBuf::from(ca));
    }

    for provider in providers {
        let Some(raw_p) = raw_provider(raw, &provider.name) else {
            continue;
        };
        if options.proxy.is_none() {
            if let Some(proxy) = extract_string(raw_p, PROXY_KEYS) {
                options.proxy = Some(proxy);
            }
        }
        if options.tls_extra_ca_file.is_none() {
            if let Some(ca) = extract_string(raw_p, CA_FILE_KEYS) {
                options.tls_extra_ca_file = Some(PathBuf::from(ca));
            }
        }
    }

    options
}

/// Construct a [`ModelsBackend`] from `models.json` + `auth.json` held by the
/// config store.
///
/// Per-provider custom `headers` map onto [`ProviderDefinition`]; the registry
/// level `ProviderOptions` carries the extra root CA file and outbound proxy.
/// Timeouts / retry defaults come from [`ProviderOptions::default`].
pub fn registry_from_config(store: &ConfigStore) -> Result<ModelsBackend, RuntimeError> {
    let raw = read_raw_models(store);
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

        let headers = raw_provider(&raw, &provider.name)
            .map(extract_headers)
            .unwrap_or_default();

        definitions.push(ProviderDefinition {
            name: provider.name.clone(),
            api: map_api(provider.api),
            base_url: provider.base_url.clone(),
            headers,
            models,
        });

        if let Some(key) = store.auth().get(&provider.name) {
            credentials.insert(provider.name.clone(), key);
        }
    }

    let options = extract_options(&raw, &store.models().providers);
    let registry = Arc::new(ProviderRegistry::new(definitions, credentials, options));

    Ok(ModelsBackend {
        client: registry.clone() as Arc<dyn ModelClient>,
        resolver: registry.clone() as Arc<dyn ModelResolver>,
        registry: Some(registry),
    })
}
