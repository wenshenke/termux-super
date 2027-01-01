//! Shared active tool set (design 6.3.1): the set of tools currently callable
//! by the model, with the Pi exposure rules enforced centrally.

use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};

use agent_core::tools::ToolRegistry;
use agent_protocol::ToolExposure;

/// Callback invoked after the active tool set changes, carrying the new
/// active tool names in stable sorted order. The session runtime turns this
/// into an `ActiveToolsChanged` event plus an `active_tools_change` session
/// entry, and triggers incremental `toolsAdded` / `toolsRemoved` declarations.
pub type ActiveToolsChangeCallback = Arc<dyn Fn(&[String]) + Send + Sync>;

/// Concurrency-safe view of the active tool set.
///
/// Rules (design 6.3.1 / 6.1.5):
/// - `Core` tools are always active and can never be turned off;
/// - `Hidden` tools and unknown names are silently ignored;
/// - `Active` / `Deferred` tools are active only when explicitly listed.
#[derive(Clone)]
pub struct ActiveToolSet {
    inner: Arc<RwLock<BTreeSet<String>>>,
    on_change: ActiveToolsChangeCallback,
}

impl std::fmt::Debug for ActiveToolSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveToolSet")
            .field("active", &self.active_names())
            .finish()
    }
}

impl ActiveToolSet {
    /// Build an empty active set. `on_change` is invoked on every mutation.
    pub fn new(on_change: ActiveToolsChangeCallback) -> Self {
        Self {
            inner: Arc::new(RwLock::new(BTreeSet::new())),
            on_change,
        }
    }

    /// Replace the active set with the requested names, applying the exposure
    /// rules against `registry`. Returns the resulting active tool names.
    pub async fn set_active(&self, requested: &[String], registry: &ToolRegistry) -> Vec<String> {
        let decls = registry.declarations();
        let core: BTreeSet<String> = decls
            .iter()
            .filter(|d| d.exposure == ToolExposure::Core)
            .map(|d| d.name.clone())
            .collect();

        let mut next: BTreeSet<String> = core.clone();
        for name in requested {
            if let Some(decl) = decls.iter().find(|d| &d.name == name) {
                if decl.is_activatable() {
                    next.insert(name.clone());
                }
            }
            // Unknown names and Hidden tools are silently ignored.
        }

        {
            let mut guard = self.inner.write().unwrap();
            *guard = next;
        }
        let names = self.active_names();
        (self.on_change)(&names);
        names
    }

    /// Seed the active set from the registry's default active tools.
    pub async fn seed(&self, registry: &ToolRegistry) -> Vec<String> {
        let defaults: Vec<String> = registry
            .declarations()
            .into_iter()
            .filter(|d| d.is_active_by_default())
            .map(|d| d.name)
            .collect();
        self.set_active(&defaults, registry).await
    }

    /// Current active tool names in sorted order.
    pub fn active_names(&self) -> Vec<String> {
        self.inner.read().unwrap().iter().cloned().collect()
    }

    /// Whether a tool is currently active.
    pub fn is_active(&self, name: &str) -> bool {
        self.inner.read().unwrap().contains(name)
    }

    /// Add the given names to the active set (activation-only; never removes
    /// tools). Unknown / hidden names are ignored.
    pub async fn activate(&self, names: &[String], registry: &ToolRegistry) -> Vec<String> {
        let mut current = self.active_names();
        for name in names {
            current.push(name.clone());
        }
        self.set_active(&current, registry).await
    }
}
