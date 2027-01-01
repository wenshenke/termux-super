//! `ConfigStore`: loads and hot-reloads `settings.json`, `models.json`,
//! `auth.json` from the agent root (design 11.2).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::auth::AuthStore;
use super::models::ModelsConfig;
use super::settings::Settings;
use crate::error::StoreResult;
use crate::fs::{self, mtime};
use crate::paths::AgentPaths;

/// Holds the three config documents in memory, tracking their mtimes so a
/// external edit (e.g. vim in Termux) can be picked up on the next turn.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    paths: AgentPaths,
    settings: Settings,
    models: ModelsConfig,
    auth: AuthStore,
    mtimes: HashMap<PathBuf, Option<SystemTime>>,
}

impl ConfigStore {
    /// Load all three documents from the given agent root directory.
    pub fn load_from(root: impl AsRef<Path>) -> StoreResult<Self> {
        let paths = AgentPaths::new(root.as_ref());
        Self::with_paths(paths)
    }

    /// Load all three documents from an explicit [`AgentPaths`].
    pub fn with_paths(paths: AgentPaths) -> StoreResult<Self> {
        let settings = fs::read_json_or_default(&paths.settings_path())?;
        let models = fs::read_json_or_default(&paths.models_path())?;
        let auth = AuthStore::load_from(&paths.auth_path())?;

        let mut mtimes = HashMap::new();
        mtimes.insert(paths.settings_path(), mtime(&paths.settings_path()));
        mtimes.insert(paths.models_path(), mtime(&paths.models_path()));
        mtimes.insert(paths.auth_path(), mtime(&paths.auth_path()));

        Ok(Self {
            paths,
            settings,
            models,
            auth,
            mtimes,
        })
    }

    /// Agent paths used by this store.
    pub fn paths(&self) -> &AgentPaths {
        &self.paths
    }

    /// Current settings (cached).
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Current model / provider configuration (cached).
    pub fn models(&self) -> &ModelsConfig {
        &self.models
    }

    /// Current auth store (cached).
    pub fn auth(&self) -> &AuthStore {
        &self.auth
    }

    /// Replace the cached settings and persist `settings.json` atomically.
    pub fn set_settings(&mut self, settings: Settings) -> StoreResult<()> {
        self.settings = settings;
        self.save_settings()
    }

    /// Replace the cached models config and persist `models.json` atomically.
    pub fn set_models(&mut self, models: ModelsConfig) -> StoreResult<()> {
        self.models = models;
        self.save_models()
    }

    /// Replace the cached auth store and persist `auth.json` atomically.
    pub fn set_auth(&mut self, auth: AuthStore) -> StoreResult<()> {
        self.auth = auth;
        self.save_auth()
    }

    /// Persist only `settings.json`.
    pub fn save_settings(&self) -> StoreResult<()> {
        fs::atomic_write_json(&self.paths.settings_path(), &self.settings)
    }

    /// Persist only `models.json`.
    pub fn save_models(&self) -> StoreResult<()> {
        fs::atomic_write_json(&self.paths.models_path(), &self.models)
    }

    /// Persist only `auth.json` (0600).
    pub fn save_auth(&self) -> StoreResult<()> {
        self.auth.save_to(&self.paths.auth_path())
    }

    /// Persist all three documents.
    pub fn save_all(&self) -> StoreResult<()> {
        self.save_settings()?;
        self.save_models()?;
        self.save_auth()
    }

    /// Check mtimes of the three config files. Returns `true` if at least one
    /// changed externally and was reloaded; `false` when everything is still
    /// fresh. Corrupt files are backed up and reset to defaults on reload.
    pub fn reload_if_changed(&mut self) -> StoreResult<bool> {
        let mut changed = false;

        let settings_path = self.paths.settings_path();
        if self.mtime_changed(&settings_path) {
            self.settings = fs::read_json_or_default(&settings_path)?;
            changed = true;
        }

        let models_path = self.paths.models_path();
        if self.mtime_changed(&models_path) {
            self.models = fs::read_json_or_default(&models_path)?;
            changed = true;
        }

        let auth_path = self.paths.auth_path();
        if self.mtime_changed(&auth_path) {
            self.auth = AuthStore::load_from(&auth_path)?;
            changed = true;
        }

        Ok(changed)
    }

    fn mtime_changed(&mut self, path: &Path) -> bool {
        let current = mtime(path);
        let previous = self.mtimes.insert(path.to_path_buf(), current);
        previous.as_ref() != Some(&current)
    }
}

impl ConfigStore {
    /// Convenience: resolve a secret for a provider, reading cached auth.
    pub fn api_key(&self, provider: &str) -> Option<String> {
        self.auth.get(provider)
    }
}
