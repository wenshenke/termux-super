//! `LocalShellRunner`: headless shell execution on Unix (design 6.1.1 / 13.2).
//!
//! The runner implements [`ShellRunner`] directly on `tokio::process`:
//! - child starts in its own session / process group (`setsid`, PGID == pid);
//! - stdout and stderr are merged onto a single pipe (`dup2` in `pre_exec`);
//! - output is decoded with an incremental UTF-8 decoder so a multi-byte
//!   character split across pipe reads is never torn;
//! - the child exit and the pipe EOF are monitored independently: if the
//!   shell exited but background children kept the pipe open, the read stops
//!   after a ~1.5s grace period with a `background_warning` instead of
//!   hanging forever;
//! - timeout / cancellation kills the whole process group (SIGTERM, then
//!   SIGKILL after a short grace period).

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use std::process::Stdio;

use async_trait::async_trait;
use encoding_rs::UTF_8;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Mutex;

use bridge_api::{BridgeError, OutputCallback, ShellOutput, ShellRequest, ShellRunner};

/// Grace period after the shell exited before we stop reading a pipe held
/// open by background children.
const BACKGROUND_GRACE: Duration = Duration::from_millis(1500);
/// Polling interval for the background-children grace check.
const GRACE_TICK: Duration = Duration::from_millis(100);
/// Time to wait for SIGTERM to take effect before escalating to SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(1);

#[cfg(unix)]
struct ChildState {
    exited: AtomicBool,
    exit_time: Mutex<Option<Instant>>,
    status: Mutex<Option<Result<std::process::ExitStatus, std::io::Error>>>,
}

#[cfg(unix)]
impl ChildState {
    fn new() -> Self {
        Self {
            exited: AtomicBool::new(false),
            exit_time: Mutex::new(None),
            status: Mutex::new(None),
        }
    }
}

/// Unix process-based shell runner used by the `bash` tool, tests and the
/// file-engine toolchain.
#[derive(Debug, Default)]
pub struct LocalShellRunner;

impl LocalShellRunner {
    /// Resolve the default shell binary: Termux `$PREFIX/bin/bash`, then
    /// `/bin/bash`, falling back to `/system/bin/sh`.
    pub fn default_shell() -> String {
        if let Ok(prefix) = std::env::var("PREFIX") {
            let bash = Path::new(&prefix).join("bin/bash");
            if bash.exists() {
                return bash.to_string_lossy().into_owned();
            }
        }
        if Path::new("/bin/bash").exists() {
            "/bin/bash".to_string()
        } else {
            "/system/bin/sh".to_string()
        }
    }
}

#[async_trait]
impl ShellRunner for LocalShellRunner {
    async fn run(
        &self,
        request: ShellRequest,
        on_output: OutputCallback,
    ) -> Result<ShellOutput, BridgeError> {
        Self::run_unix(request, on_output).await
    }
}

#[cfg(unix)]
impl LocalShellRunner {
    async fn run_unix(
        request: ShellRequest,
        on_output: OutputCallback,
    ) -> Result<ShellOutput, BridgeError> {
        let shell = request
            .shell_path
            .clone()
            .unwrap_or_else(Self::default_shell);

        let mut command = Command::new(shell);
        command.args(["-c", &request.command]);

        if let Some(workdir) = &request.workdir {
            command.current_dir(workdir);
        }

        if !request.env.is_empty() {
            command.env_clear();
            for (key, value) in &request.env {
                command.env(key, value);
            }
        }

        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());

        // New session/process group; merge stderr into the stdout pipe.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::dup2(1, 2);
                Ok(())
            });
        }

        let mut child = command
            .spawn()
            .map_err(|e| BridgeError::new("spawn_failed", format!("failed to spawn shell: {e}")))?;

        let pid = child.id().unwrap_or(0);
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| BridgeError::new("spawn_failed", "shell stdout pipe unavailable"))?;
        // stderr is redirected onto stdout in pre_exec; drop its read end.
        let _stderr = child.stderr.take();

        let state = Arc::new(ChildState::new());
        let wait_state = state.clone();
        tokio::spawn(async move {
            let status = child.wait().await;
            wait_state.exited.store(true, Ordering::SeqCst);
            *wait_state.exit_time.lock().await = Some(Instant::now());
            *wait_state.status.lock().await = Some(status);
        });

        let start = Instant::now();
        let mut decoder = UTF_8.new_decoder();
        let mut chunk: Vec<u8> = Vec::new();
        let mut timed_out = false;
        let mut cancelled = false;
        let mut background_warning: Option<String> = None;

        let mut timeout_future: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
            match request.timeout_secs {
                Some(secs) => Box::pin(tokio::time::sleep(Duration::from_secs(secs))),
                None => Box::pin(std::future::pending()),
            };

        loop {
            tokio::select! {
                read_result = stdout.read_buf(&mut chunk) => {
                    match read_result {
                        Ok(0) => break,
                        Ok(_) => {
                            let mut decoded = String::with_capacity(chunk.len());
                            let (_, _, _) = decoder.decode_to_string(&chunk, &mut decoded, false);
                            if !decoded.is_empty() {
                                on_output(&decoded);
                            }
                            chunk.clear();
                        }
                        Err(_) => break,
                    }
                }
                _ = &mut timeout_future => {
                    timed_out = true;
                    break;
                }
                _ = request.cancel.cancelled() => {
                    cancelled = true;
                    break;
                }
                _ = tokio::time::sleep(GRACE_TICK) => {
                    if state.exited.load(Ordering::SeqCst) {
                        let exit_time = *state.exit_time.lock().await;
                        let elapsed = exit_time.map(|t| t.elapsed()).unwrap_or_default();
                        if elapsed >= BACKGROUND_GRACE {
                            background_warning = Some(
                                "主命令已退出，仍有后台子进程持有输出句柄；如需管理后台服务建议使用 tmux 或显式重定向输出到文件（如 `nohup ... >log 2>&1 &`）。".to_string(),
                            );
                            break;
                        }
                    }
                }
            }
        }

        // Flush any incomplete trailing multi-byte sequence.
        let mut tail = String::new();
        let (_, _, _) = decoder.decode_to_string(&[], &mut tail, true);
        if !tail.is_empty() {
            on_output(&tail);
        }

        // For a normal (non-killed) exit, give the wait task a brief bound to
        // record the real exit status before we read it.
        if !timed_out && !cancelled {
            let _ = tokio::time::timeout(Duration::from_secs(1), wait_for_exit(&state)).await;
        }

        let mut killed_by: Option<i32> = None;
        if timed_out || cancelled {
            kill_group(pid, libc::SIGTERM);
            let escalate = tokio::time::sleep(TERM_GRACE);
            tokio::select! {
                _ = wait_for_exit(&state) => {}
                _ = escalate => {
                    kill_group(pid, libc::SIGKILL);
                    killed_by = Some(libc::SIGKILL);
                }
            }
        }

        let status_guard = state.status.lock().await;
        let exit_code = match killed_by {
            Some(sig) => 128 + sig,
            None => match &*status_guard {
                Some(Ok(status)) => status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(libc::SIGTERM)),
                Some(Err(_)) => 128 + libc::SIGTERM,
                None => 128 + libc::SIGTERM,
            },
        };
        drop(status_guard);

        let shell_exited_after_ms =
            (*state.exit_time.lock().await).map(|t| t.duration_since(start).as_millis() as u64);

        let wall_time_ms = start.elapsed().as_millis() as u64;
        let success = exit_code == 0 && !timed_out && !cancelled;

        Ok(ShellOutput {
            exit_code,
            success,
            timed_out,
            cancelled,
            wall_time_ms,
            shell_exited_after_ms,
            background_warning,
        })
    }
}

#[cfg(unix)]
fn kill_group(pid: u32, signal: i32) {
    if pid == 0 {
        return;
    }
    // SAFETY: pid is a valid spawned child; negative pid targets its PGID.
    unsafe {
        libc::killpg(pid as i32, signal);
    }
}

#[cfg(unix)]
async fn wait_for_exit(state: &ChildState) {
    while !state.exited.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
