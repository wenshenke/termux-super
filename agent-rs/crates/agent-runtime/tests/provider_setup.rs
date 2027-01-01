use std::fs;
use std::sync::Arc;

use agent_core::model::{
    ModelClient, ModelError, ModelErrorKind, ModelInfo, ModelRequest, ModelResolver, ModelStream,
    ResolvedModel,
};
use agent_core::LocalShellRunner;
use agent_protocol::AgentCommand;
use agent_runtime::{
    bridge_stubs::{UnsupportedBrowserBridge, UnsupportedFilesUiBridge, UnsupportedTerminalBridge},
    registry_from_config, AgentRuntime, ProviderSetup, RuntimeOptions,
};
use bridge_api::HostBridges;
use session_store::config::ConfigStore;
use session_store::paths::AgentPaths;
use tempfile::TempDir;

/// Resolver/backend with no configured model (simulates first-run, no Key).
struct EmptyClient;
struct EmptyResolver;

#[async_trait::async_trait]
impl ModelClient for EmptyClient {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        Ok(rx)
    }
}

#[async_trait::async_trait]
impl ModelResolver for EmptyResolver {
    async fn resolve(&self, _provider: &str, _model_id: &str) -> Result<ResolvedModel, ModelError> {
        Err(ModelError::new(
            ModelErrorKind::Config,
            "no model configured",
        ))
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        Vec::new()
    }
}

fn build_options(temp: &TempDir) -> RuntimeOptions {
    let paths = AgentPaths::from_home(Some(temp.path()));
    let config = ConfigStore::with_paths(paths.clone()).expect("config");
    let models = registry_from_config(&config).expect("models");
    let bridges = HostBridges {
        shell: Arc::new(LocalShellRunner),
        terminal: Arc::new(UnsupportedTerminalBridge),
        browser: Arc::new(UnsupportedBrowserBridge),
        files_ui: Arc::new(UnsupportedFilesUiBridge),
    };
    RuntimeOptions {
        paths,
        bridges,
        models,
        bundled_skills_dir: None,
        external_extensions_dir: None,
        default_cwd: temp.path().to_path_buf(),
        initial_session_file: None,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    }
}

#[tokio::test]
async fn prompt_without_config_is_rejected_with_model_config_error() {
    let temp = TempDir::new().expect("temp");
    let options = build_options(&temp);
    let paths = options.paths.clone();
    let empty = agent_runtime::ModelsBackend {
        client: Arc::new(EmptyClient),
        resolver: Arc::new(EmptyResolver),
        registry: None,
    };
    let options = RuntimeOptions {
        models: empty,
        ..options
    };
    let _ = paths;

    let runtime = AgentRuntime::new(options).expect("runtime");
    let handle = runtime.handle();
    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: "你好".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;

    assert!(!reply.ok, "expected rejection");
    let err = reply.error.expect("error payload");
    assert_eq!(err.code, "model_config");
    assert!(!err.message.is_empty(), "message should explain");
    assert!(err.hint.is_some(), "hint should guide to setup card");
    runtime.shutdown().await;
}

#[tokio::test]
async fn apply_provider_setup_persists_reloads_and_preserves_fields() {
    let temp = TempDir::new().expect("temp");
    let paths = AgentPaths::from_home(Some(temp.path()));
    fs::create_dir_all(paths.root()).expect("create root");

    // Pre-existing custom fields that must survive the apply.
    fs::write(
        paths.settings_path(),
        r#"{ "defaultProvider": "old", "theme": "dark", "skillsExtraDirs": ["/sd/skills"] }"#,
    )
    .expect("write settings");
    fs::write(
        paths.models_path(),
        r#"{ "providers": [{ "name": "old", "api": "anthropic", "models": [] }] }"#,
    )
    .expect("write models");

    let options = build_options(&temp);
    let runtime = AgentRuntime::new(options).expect("runtime");
    let handle = runtime.handle();

    let setup = ProviderSetup {
        name: "custom".to_string(),
        api: "openai-chat".to_string(),
        base_url: "https://example.com/v1".to_string(),
        api_key: "sk-test-secret".to_string(),
        model_id: "gpt-x".to_string(),
    };
    let reply = handle.apply_provider_setup(setup).await;
    assert!(reply.ok, "{:?}", reply.error);

    // auth.json exists, 0600, and readable through ConfigStore.
    let auth = paths.auth_path();
    assert!(auth.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&auth).expect("auth meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let config = ConfigStore::with_paths(paths.clone()).expect("config");
    assert_eq!(config.api_key("custom").as_deref(), Some("sk-test-secret"));

    // models.json parses and advertises the new model; old provider kept.
    let backend = registry_from_config(&config).expect("reload models");
    let ids: Vec<String> = backend
        .resolver
        .list_models()
        .into_iter()
        .map(|m| format!("{}/{}", m.provider, m.model_id))
        .collect();
    assert!(ids.contains(&"custom/gpt-x".to_string()));
    let models_raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(paths.models_path()).expect("read models"))
            .expect("models json");
    let names: Vec<&str> = models_raw["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(names.contains(&"old"));
    assert!(names.contains(&"custom"));

    // settings.json defaults updated, custom fields preserved.
    let settings_raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(paths.settings_path()).expect("read settings"))
            .expect("settings json");
    assert_eq!(settings_raw["defaultProvider"], "custom");
    assert_eq!(settings_raw["defaultModel"], "gpt-x");
    assert_eq!(settings_raw["theme"], "dark");
    assert_eq!(settings_raw["skillsExtraDirs"][0], "/sd/skills");

    // Snapshot reflects the new active provider/model.
    let snap = handle.snapshot().await;
    assert_eq!(snap.provider, "custom");
    assert_eq!(snap.model_id, "gpt-x");

    // reload_models is idempotent.
    let reply = handle.reload_models().await;
    assert!(reply.ok, "{:?}", reply.error);
    assert_eq!(reply.data["defaultProvider"], "custom");
    assert_eq!(reply.data["defaultModel"], "gpt-x");

    runtime.shutdown().await;
}
