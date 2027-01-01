//! Assembly options handed to [`crate::AgentRuntime`].

use std::path::PathBuf;

use bridge_api::HostBridges;
use session_store::paths::AgentPaths;

use crate::models::ModelsBackend;

/// Full set of inputs needed to assemble a runtime session boundary.
#[derive(Clone)]
pub struct RuntimeOptions {
    /// Resolved agent directory layout (sessions, skills, prompts, config).
    pub paths: AgentPaths,
    /// Host bridges (shell + terminal / browser / file-manager UI bridges).
    pub bridges: HostBridges,
    /// Model backend (client + resolver). Production callers build it via
    /// [`crate::registry_from_config`]; tests may inject a scripted mock.
    pub models: ModelsBackend,
    /// Read-only bundled skill directory shipped with the host app.
    pub bundled_skills_dir: Option<PathBuf>,
    /// Directory scanned for external subprocess extensions. `None` falls
    /// back to `paths.extensions_dir()`.
    pub external_extensions_dir: Option<PathBuf>,
    /// Default working directory for new sessions.
    pub default_cwd: PathBuf,
    /// Open this existing session file instead of creating a new one.
    pub initial_session_file: Option<PathBuf>,
    /// Whether a UI client is attached at startup (extensions gate prompts).
    pub ui_attached: bool,
    /// Extra skill directories from `settings.skillsExtraDirs`.
    pub extra_skill_dirs: Vec<String>,
}

impl RuntimeOptions {
    /// Resolve the effective external extensions directory.
    pub fn external_dir(&self) -> PathBuf {
        self.external_extensions_dir
            .clone()
            .unwrap_or_else(|| self.paths.extensions_dir())
    }
}
