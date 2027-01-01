//! Tool runtime model: the [`Tool`] trait, the execution context handed to
//! tools, the registry and the per-file mutation queue.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use agent_protocol::{ToolDeclaration, ToolResultPayload};
use bridge_api::ShellRunner;

use crate::file_queue::FileMutationQueue;

/// Settings consumed by the `bash` tool and the shell environment builder.
#[derive(Debug, Clone, Default)]
pub struct BashSettings {
    /// Command prefix prepended to every `bash` invocation (`settings.json: bashCommandPrefix`).
    pub command_prefix: String,
    /// Extra non-sensitive environment variables (`settings.json: bashExtraEnv`).
    pub extra_env: BTreeMap<String, String>,
    /// Whether to expose `PI_*` session metadata to bash children.
    pub expose_session_env: bool,
    /// `PI_SESSION_ID`, `PI_SESSION_FILE`, `PI_PROVIDER`, `PI_MODEL`, `PI_REASONING_LEVEL`.
    pub session_env: BTreeMap<String, String>,
    /// Explicit shell binary. `None` = platform default.
    pub shell_path: Option<String>,
    /// Temp dir for truncated-output spill files and other temp artifacts.
    pub temp_dir: Option<String>,
    /// `$HOME` override.
    pub home: Option<String>,
}

/// Incremental update emitted by a running tool towards the UI card.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolUpdate {
    pub call_id: String,
    /// Tool-defined partial result (for `bash`: `{ "output": "<tail preview>" }`).
    pub partial: Value,
}

/// Clone-able sink tools use to emit [`ToolUpdate`]s while running.
#[derive(Clone)]
pub struct UpdateEmitter {
    inner: Arc<dyn Fn(ToolUpdate) + Send + Sync>,
}

impl UpdateEmitter {
    pub fn new(inner: Arc<dyn Fn(ToolUpdate) + Send + Sync>) -> Self {
        Self { inner }
    }

    /// An emitter that drops every update (used by tests and non-streaming callers).
    pub fn noop() -> Self {
        Self::new(Arc::new(|_| {}))
    }

    pub fn emit(&self, update: ToolUpdate) {
        (self.inner)(update);
    }
}

impl std::fmt::Debug for UpdateEmitter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UpdateEmitter")
    }
}

/// One tool invocation request (arguments already parsed into JSON).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInvocation {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
}

/// Execution context passed to every tool call.
#[derive(Clone)]
pub struct ToolContext {
    pub session_id: String,
    /// Session working directory at the time of the call.
    pub cwd: String,
    pub cancel: CancellationToken,
    /// Shell runner used by `bash` (and any extension that shells out).
    pub shell: Arc<dyn ShellRunner>,
    /// Shared per-file mutation queue (`edit` / `write` / extension file tools).
    pub file_queue: Arc<FileMutationQueue>,
    /// Emitter for streaming partial updates.
    pub updates: UpdateEmitter,
    /// Callback used by `bash` to persist a new session cwd when `workdir` is given.
    pub cwd_setter: Arc<dyn Fn(String) + Send + Sync>,
    /// Whether the current model accepts image input (`read` tool image handling).
    pub supports_images: bool,
    pub bash: BashSettings,
}

impl std::fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolContext")
            .field("session_id", &self.session_id)
            .field("cwd", &self.cwd)
            .field("supports_images", &self.supports_images)
            .finish()
    }
}

/// A model-callable tool. The declaration is static; `execute` performs the work.
#[async_trait]
pub trait Tool: Send + Sync {
    fn declaration(&self) -> ToolDeclaration;

    /// Execute the tool. Implementations must not panic on bad input; panics
    /// are caught by the loop and turned into an error tool result.
    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload;
}

/// Error while registering a tool.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("tool '{0}' is already registered")]
    Duplicate(String),
    #[error("invalid tool declaration: {0}")]
    Invalid(String),
}

/// Read-mostly registry of every registered tool. Mutated only while
/// extensions initialize; afterwards it is shared behind an `Arc`.
#[derive(Default)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a tool. Duplicate names and empty names are rejected.
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Result<(), RegistryError> {
        let name = tool.declaration().name;
        if name.trim().is_empty() {
            return Err(RegistryError::Invalid("empty tool name".into()));
        }
        if self.tools.iter().any(|t| t.declaration().name == name) {
            return Err(RegistryError::Duplicate(name));
        }
        self.tools.push(tool);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools
            .iter()
            .find(|t| t.declaration().name == name)
            .cloned()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.declaration().name == name)
    }

    /// All tool declarations in registration order.
    pub fn declarations(&self) -> Vec<ToolDeclaration> {
        self.tools.iter().map(|t| t.declaration()).collect()
    }

    /// All registered tools in registration order.
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.clone()
    }

    pub fn names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.declaration().name).collect()
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

impl std::fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRegistry")
            .field("tools", &self.names())
            .finish()
    }
}

pub mod bash;
pub mod edit;
pub mod read;
pub mod write;

/// The four built-in core tools: `bash`, `read`, `edit`, `write`.
/// All are `exposure=Core` and active by default (design 6.1).
pub fn core_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(bash::BashTool),
        Arc::new(read::ReadTool),
        Arc::new(edit::EditTool),
        Arc::new(write::WriteTool),
    ]
}
