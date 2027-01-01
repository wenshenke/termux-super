//! ProviderOptions mapping: custom headers, proxy and extra root CA file read
//! from `models.json` and handed to the provider registry/client.

use std::fs;

use agent_runtime::registry_from_config;
use session_store::config::ConfigStore;
use session_store::paths::AgentPaths;
use tempfile::TempDir;

#[tokio::test]
async fn headers_proxy_and_extra_ca_are_mapped_to_registry() {
    let temp = TempDir::new().expect("temp");
    let paths = AgentPaths::new(temp.path().to_path_buf());
    fs::create_dir_all(paths.root()).expect("root");

    let ca_path = temp.path().join("ca.pem");
    fs::write(&ca_path, "----- CERTIFICATE -----").expect("ca pem");

    fs::write(
        paths.models_path(),
        serde_json::json!({
            "providers": [
                {
                    "name": "gateway",
                    "api": "openai-chat",
                    "baseUrl": "https://gw.example.com/v1",
                    "headers": { "X-Foo": "bar", "X-Tenant": "t1" },
                    "proxy": "http://127.0.0.1:7890",
                    "tlsExtraCaFile": ca_path,
                    "models": [{
                        "id": "m1", "name": "M1", "contextWindow": 8192, "maxTokens": 2048,
                        "supportsImages": false, "supportsReasoning": false
                    }]
                },
                {
                    "name": "plain",
                    "api": "anthropic",
                    "models": [{
                        "id": "m2", "contextWindow": 4096, "maxTokens": 1024,
                        "supportsImages": false, "supportsReasoning": false
                    }]
                }
            ]
        })
        .to_string(),
    )
    .expect("models.json");

    let store = ConfigStore::with_paths(paths).expect("store");
    let backend = registry_from_config(&store).expect("backend");

    let options = backend.registry.as_ref().expect("registry").options();
    assert_eq!(options.proxy.as_deref(), Some("http://127.0.0.1:7890"));
    assert_eq!(
        options.tls_extra_ca_file.as_deref(),
        Some(ca_path.as_path())
    );

    let resolved = backend
        .resolver
        .resolve("gateway", "m1")
        .await
        .expect("resolve gateway");
    let mut headers = resolved.headers;
    headers.sort();
    assert_eq!(
        headers,
        vec![
            ("X-Foo".to_string(), "bar".to_string()),
            ("X-Tenant".to_string(), "t1".to_string()),
        ]
    );

    let plain = backend
        .resolver
        .resolve("plain", "m2")
        .await
        .expect("resolve plain");
    assert!(plain.headers.is_empty());
}

#[tokio::test]
async fn missing_config_falls_back_to_default_transport_options() {
    let temp = TempDir::new().expect("temp");
    let paths = AgentPaths::new(temp.path().to_path_buf());
    fs::create_dir_all(paths.root()).expect("root");

    let store = ConfigStore::with_paths(paths).expect("store");
    let backend = registry_from_config(&store).expect("backend");

    let options = backend.registry.as_ref().expect("registry").options();
    assert!(options.proxy.is_none());
    assert!(options.tls_extra_ca_file.is_none());
}

#[tokio::test]
async fn snake_case_tls_keys_are_recognised() {
    let temp = TempDir::new().expect("temp");
    let paths = AgentPaths::new(temp.path().to_path_buf());
    fs::create_dir_all(paths.root()).expect("root");

    let ca_path = temp.path().join("extra-ca.pem");
    fs::write(&ca_path, "PEM").expect("ca pem");

    fs::write(
        paths.models_path(),
        serde_json::json!({
            "proxy": "socks5://127.0.0.1:1080",
            "tls_extra_ca_file": ca_path,
            "providers": [{
                "name": "p",
                "api": "anthropic",
                "models": [{
                    "id": "m", "contextWindow": 4096, "maxTokens": 1024
                }]
            }]
        })
        .to_string(),
    )
    .expect("models.json");

    let store = ConfigStore::with_paths(paths).expect("store");
    let backend = registry_from_config(&store).expect("backend");
    let options = backend.registry.as_ref().expect("registry").options();
    assert_eq!(options.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
    assert_eq!(
        options.tls_extra_ca_file.as_deref(),
        Some(ca_path.as_path())
    );
}
