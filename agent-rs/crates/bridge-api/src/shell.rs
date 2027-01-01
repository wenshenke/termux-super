//! `ShellRunner`: headless shell execution used by the `bash` tool and by the
//! file manager toolchain runner.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::error::BridgeError;

/// Callback invoked with decoded output text as it arrives. Chunks are
/// guaranteed to be valid UTF-8 (the runner uses an incremental decoder so a
/// multi-byte character split across pipe reads is never torn).
pub type OutputCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Request to run one shell command.
#[derive(Clone)]
pub struct ShellRequest {
    /// The shell script passed as `bash -c <command>` (or `sh -c` fallback).
    pub command: String,
    /// Working directory. `None` lets the runner use its default (`$HOME`).
    pub workdir: Option<String>,
    /// Wall-clock timeout in seconds. When it fires the whole process group is killed.
    pub timeout_secs: Option<u64>,
    /// Full environment for the child process. When empty the runner uses the default env.
    pub env: BTreeMap<String, String>,
    /// Explicit shell binary override (`None` = runner default).
    pub shell_path: Option<String>,
    /// Cancelled by `AgentCommand::Abort`; the runner must kill the process group.
    pub cancel: CancellationToken,
}

impl Default for ShellRequest {
    fn default() -> Self {
        Self {
            command: String::new(),
            workdir: None,
            timeout_secs: None,
            env: BTreeMap::new(),
            shell_path: None,
            cancel: CancellationToken::new(),
        }
    }
}

impl std::fmt::Debug for ShellRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellRequest")
            .field("command", &self.command)
            .field("workdir", &self.workdir)
            .field("timeout_secs", &self.timeout_secs)
            .field("shell_path", &self.shell_path)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Terminal status of a shell execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellOutput {
    /// Real exit code, or `128 + signal` when killed by a signal.
    pub exit_code: i32,
    /// `exit_code == 0 && !timed_out && !cancelled`.
    pub success: bool,
    pub timed_out: bool,
    pub cancelled: bool,
    pub wall_time_ms: u64,
    /// How long after start the main shell process exited (ms), when observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_exited_after_ms: Option<u64>,
    /// Set when the main shell exited but background children kept the output
    /// pipe open past the grace period (the runner stopped reading in time
    /// instead of hanging forever).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_warning: Option<String>,
}

/// Runs one shell command to completion, streaming output through `on_output`.
///
/// Contract (implementations MUST follow):
/// - Child is started in a new session / process group (`setsid`), PGID == child pid.
/// - stdout and stderr are merged onto a single pipe so ordering matches a terminal.
/// - On timeout or cancellation the whole process group is killed (SIGTERM,
///   then SIGKILL after a short grace period).
/// - If the shell process exits but the pipe stays open because background
///   children inherited it, wait a short grace period (~1.5s), then stop
///   reading and set `background_warning` — never hang until the timeout.
/// - Output is decoded incrementally as UTF-8 (lossy for invalid bytes, but
///   never splitting a valid multi-byte character across chunk boundaries).
#[async_trait]
pub trait ShellRunner: Send + Sync {
    async fn run(
        &self,
        request: ShellRequest,
        on_output: OutputCallback,
    ) -> Result<ShellOutput, BridgeError>;
}
