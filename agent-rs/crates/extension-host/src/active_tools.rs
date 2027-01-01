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
///
/// The exposure rules are snapshotted from the registry once at
/// [`ActiveToolSet::seed`]; subsequent activation / deactivation operates on
/// the snapshot, so the active set never needs a mutable registry handle.
#[derive(Clone)]
pub struct ActiveToolSet {
    inner: Arc<RwLock<BTreeSet<String>>>,
    core: Arc<RwLock<BTreeSet<String>>>,
    activatable: Arc<RwLock<BTreeSet<String>>>,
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
            core: Arc::new(RwLock::new(BTreeSet::new())),
            activatable: Arc::new(RwLock::new(BTreeSet::new())),
            on_change,
        }
    }

    /// Snapshot the exposure rules from `registry` and seed the active set
    /// with the default-active tools.
    pub async fn seed(&self, registry: &ToolRegistry) -> Vec<String> {
        let decls = registry.declarations();
        let mut core = BTreeSet::new();
        let mut activatable = BTreeSet::new();
        for decl in &decls {
            if decl.exposure == ToolExposure::Core {
                core.insert(decl.name.clone());
            }
            if decl.is_activatable() {
                activatable.insert(decl.name.clone());
            }
        }
        *self.core.write().unwrap() = core;
        *self.activatable.write().unwrap() = activatable;

        let defaults: Vec<String> = decls
            .into_iter()
            .filter(|d| d.is_active_by_default())
            .map(|d| d.name)
            .collect();
        self.apply(&defaults)
    }

    /// Replace the active set with the requested names, applying the exposure
    /// rules against the snapshotted registry. Returns the resulting active
    /// tool names.
    pub async fn set_active(&self, requested: &[String]) -> Vec<String> {
        self.apply(requested)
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
    pub async fn activate(&self, names: &[String]) -> Vec<String> {
        let mut current = self.active_names();
        for name in names {
            current.push(name.clone());
        }
        self.apply(&current)
    }

    fn apply(&self, requested: &[String]) -> Vec<String> {
        let core = self.core.read().unwrap().clone();
        let activatable = self.activatable.read().unwrap().clone();
        let mut next: BTreeSet<String> = core;
        for name in requested {
            if activatable.contains(name) {
                next.insert(name.clone());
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
}
