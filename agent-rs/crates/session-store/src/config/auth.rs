//! `auth.json` store (design 5.6).
//!
//! Keys are mapped by provider name (or by an arbitrary custom name). Secrets
//! are never printed by `Debug`, are written with file permissions `0600`, and
//! may fall back to environment variables (`OPENAI_API_KEY`,
//! `ANTHROPIC_API_KEY`, or `<PROVIDER>_API_KEY` for other providers).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::error::{StoreError, StoreResult};

/// Secret material persisted in `auth.json`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthStore {
    /// Provider name / custom label → secret key.
    entries: BTreeMap<String, String>,
}

impl AuthStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve a key for a provider: stored value first, then environment
    /// fallback. Never returns an empty string.
    pub fn get(&self, provider: &str) -> Option<String> {
        if let Some(secret) = self.entries.get(provider) {
            if !secret.is_empty() {
                return Some(secret.clone());
            }
        }
        env_fallback(provider)
    }

    /// Store (or overwrite) a key under a provider / custom label.
    pub fn set(&mut self, key: impl Into<String>, secret: impl Into<String>) {
        self.entries.insert(key.into(), secret.into());
    }

    /// Remove a stored key.
    pub fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    /// All stored labels (never the secrets themselves).
    pub fn labels(&self) -> Vec<&str> {
        self.entries.keys().map(|s| s.as_str()).collect()
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Load from a JSON file. A missing file yields an empty store; malformed
    /// JSON is backed up to `.bak` and falls back to an empty store (design 11.2).
    pub fn load_from(path: &Path) -> StoreResult<Self> {
        crate::fs::read_json_or_default(path)
    }

    /// Persist to JSON with restricted permissions (0600 on Unix).
    pub fn save_to(&self, path: &Path) -> StoreResult<()> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| StoreError::config(format!("serialize auth: {e}")))?;
        super::super::fs::atomic_write(path, text.as_bytes())?;
        restrict_to_owner(path)?;
        Ok(())
    }
}

/// Environment variable fallback: known providers first, then `<PROVIDER>_API_KEY`.
fn env_fallback(provider: &str) -> Option<String> {
    let env_name = match provider.to_ascii_lowercase().as_str() {
        "openai" | "openai-chat" | "openai-responses" => "OPENAI_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        other => {
            let upper: String = other
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_uppercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            return std::env::var(format!("{upper}_API_KEY"))
                .ok()
                .filter(|s| !s.is_empty());
        }
    };
    std::env::var(env_name).ok().filter(|s| !s.is_empty())
}

#[cfg(unix)]
fn restrict_to_owner(path: &Path) -> StoreResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let perms = fs::Permissions::from_mode(0o600);
    fs::set_permissions(path, perms).map_err(|e| StoreError::io(path, e))
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) -> StoreResult<()> {
    Ok(())
}

/// Redacted debug output: secrets never appear in logs/traces.
impl std::fmt::Debug for AuthStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.entries.keys().map(|k| (k, &"***")))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_remove() {
        let mut auth = AuthStore::new();
        assert!(auth.get("openai").is_none());
        auth.set("openai", "sk-stored");
        assert_eq!(auth.get("openai").as_deref(), Some("sk-stored"));
        assert_eq!(auth.labels(), vec!["openai"]);
        auth.remove("openai");
        assert!(auth.is_empty());
    }

    #[test]
    fn debug_redacts_secrets() {
        let mut auth = AuthStore::new();
        auth.set("openai", "sk-secret-value");
        let dbg = format!("{auth:?}");
        assert!(dbg.contains("openai"));
        assert!(!dbg.contains("sk-secret-value"));
    }

    #[test]
    fn roundtrip_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        let mut auth = AuthStore::new();
        auth.set("anthropic", "sk-ant-xxx");
        auth.save_to(&path).unwrap();

        let loaded = AuthStore::load_from(&path).unwrap();
        assert_eq!(loaded.get("anthropic").as_deref(), Some("sk-ant-xxx"));
        assert_eq!(loaded.labels(), vec!["anthropic"]);
    }

    #[cfg(unix)]
    #[test]
    fn auth_file_permissions_are_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        let mut auth = AuthStore::new();
        auth.set("openai", "sk-x");
        auth.save_to(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
