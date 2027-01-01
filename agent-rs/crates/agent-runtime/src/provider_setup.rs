//! First-run / settings provider setup: persist `auth.json`, `models.json`,
//! `settings.json` and rebuild the models backend (design 11.2/11.3).

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use session_store::paths::AgentPaths;

use crate::error::RuntimeError;

/// Provider setup collected by the first-run settings card.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSetup {
    /// Provider identifier, e.g. `openai` / `anthropic` / `custom`.
    pub name: String,
    /// Wire protocol: `openai-chat` | `openai-responses` | `anthropic`.
    pub api: String,
    /// Provider base URL.
    pub base_url: String,
    /// API secret persisted to `auth.json` (0600).
    pub api_key: String,
    /// Default model id.
    pub model_id: String,
}

fn parse_api(api: &str) -> Result<&'static str, RuntimeError> {
    match api {
        "openai-chat" => Ok("openai-chat"),
        "openai-responses" => Ok("openai-responses"),
        "anthropic" => Ok("anthropic"),
        other => Err(RuntimeError::ModelConfig(format!(
            "未知 API 协议 `{other}`（应为 openai-chat / openai-responses / anthropic）"
        ))),
    }
}

/// Read a JSON document, tolerating a missing or malformed file (falls back to
/// an empty object, matching the session-store reload behavior).
fn read_json_or_default(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str::<Value>(text.trim()).unwrap_or_else(|_| Value::Object(Default::default()))
}

/// Atomically write `contents` to `path` (`.tmp` + rename + best-effort fsync).
#[allow(clippy::redundant_closure)]
fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), RuntimeError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| RuntimeError::Io(e))?;
        }
    }
    let tmp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&tmp).map_err(|e| RuntimeError::Io(e))?;
        file.write_all(contents).map_err(|e| RuntimeError::Io(e))?;
        let _ = file.sync_all();
    }
    fs::rename(&tmp, path).map_err(|e| RuntimeError::Io(e))?;
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

#[cfg(unix)]
#[allow(clippy::redundant_closure)]
fn restrict_to_owner(path: &Path) -> Result<(), RuntimeError> {
    use std::os::unix::fs::PermissionsExt;
    let perms = fs::Permissions::from_mode(0o600);
    fs::set_permissions(path, perms).map_err(|e| RuntimeError::Io(e))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) -> Result<(), RuntimeError> {
    Ok(())
}

/// Persist the provider setup to the three config documents, preserving every
/// other provider / custom field already on disk.
pub fn persist_provider_setup(
    paths: &AgentPaths,
    setup: &ProviderSetup,
) -> Result<(), RuntimeError> {
    let api = parse_api(&setup.api)?;

    // ---- auth.json: { "entries": { "<name>": "<key>" } } ----
    let auth_path = paths.auth_path();
    let mut auth = read_json_or_default(&auth_path);
    let entries = auth
        .as_object_mut()
        .ok_or_else(|| RuntimeError::ModelConfig("auth.json 格式非法".to_string()))?;
    let entries = entries
        .entry("entries")
        .or_insert_with(|| Value::Object(Default::default()));
    let entries = entries
        .as_object_mut()
        .ok_or_else(|| RuntimeError::ModelConfig("auth.json entries 格式非法".to_string()))?;
    entries.insert(setup.name.clone(), Value::String(setup.api_key.clone()));
    atomic_write(&auth_path, &serde_json::to_vec_pretty(&auth)?)?;
    restrict_to_owner(&auth_path)?;

    // ---- models.json: { "providers": [ { name, api, baseUrl, models } ] } ----
    let models_path = paths.models_path();
    let mut models = read_json_or_default(&models_path);
    let providers = models
        .as_object_mut()
        .ok_or_else(|| RuntimeError::ModelConfig("models.json 格式非法".to_string()))?;
    let providers = providers
        .entry("providers")
        .or_insert_with(|| Value::Array(Vec::new()));
    let providers = providers
        .as_array_mut()
        .ok_or_else(|| RuntimeError::ModelConfig("models.json providers 格式非法".to_string()))?;

    let model_obj = serde_json::json!({
        "id": setup.model_id,
        "name": setup.model_id,
        "contextWindow": 8192,
        "maxTokens": 2048,
        "supportsImages": false,
        "supportsReasoning": false,
    });

    match providers
        .iter_mut()
        .find(|p| p.get("name") == Some(&Value::String(setup.name.clone())))
    {
        Some(existing) => {
            if let Some(obj) = existing.as_object_mut() {
                obj.insert("api".to_string(), Value::String(api.to_string()));
                obj.insert("baseUrl".to_string(), Value::String(setup.base_url.clone()));
                obj.insert("models".to_string(), Value::Array(vec![model_obj]));
            }
        }
        None => {
            providers.push(serde_json::json!({
                "name": setup.name,
                "api": api,
                "baseUrl": setup.base_url,
                "models": [model_obj],
            }));
        }
    }
    atomic_write(&models_path, &serde_json::to_vec_pretty(&models)?)?;

    // ---- settings.json: defaultProvider / defaultModel, other keys kept ----
    let settings_path = paths.settings_path();
    let mut settings = read_json_or_default(&settings_path);
    let settings = settings
        .as_object_mut()
        .ok_or_else(|| RuntimeError::ModelConfig("settings.json 格式非法".to_string()))?;
    settings.insert(
        "defaultProvider".to_string(),
        Value::String(setup.name.clone()),
    );
    settings.insert(
        "defaultModel".to_string(),
        Value::String(setup.model_id.clone()),
    );
    atomic_write(
        &settings_path,
        &serde_json::to_vec_pretty(&Value::Object(settings.clone()))?,
    )?;

    Ok(())
}

/// Summary returned by a successful models reload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsReloadSummary {
    pub models: Vec<String>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
}

/// mtime of the newest of the three config files (used to detect external edits).
pub fn config_mtime(paths: &AgentPaths) -> Option<SystemTime> {
    [
        paths.auth_path(),
        paths.models_path(),
        paths.settings_path(),
    ]
    .iter()
    .filter_map(|p| fs::metadata(p).ok())
    .filter_map(|m| m.modified().ok())
    .max()
}

impl From<serde_json::Error> for RuntimeError {
    fn from(e: serde_json::Error) -> Self {
        RuntimeError::ModelConfig(format!("配置序列化失败: {e}"))
    }
}
