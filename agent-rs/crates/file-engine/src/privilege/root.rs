//! Persistent Root `su` interactive shell channel.
//!
//! A single `su` process is spawned once; every privileged command is sent to
//! its stdin and correlated through boundary markers on stdout. The channel
//! restarts automatically if the underlying process crashes.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex, MutexGuard};

use crate::error::{FileEngineError, FileEngineResult};
use crate::fs_ops::{FileEntry, SortOrder};
use crate::privilege::backend::FsBackend;
use crate::privilege::protocol::{
    b64_decode_str, begin_marker, parse_begin, parse_end, shell_quote,
};

/// One-shot response received from the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelResponse {
    /// Merged stdout (the command's own output).
    pub stdout: String,
    /// Exit code reported by the shell.
    pub exit_code: i32,
}

/// Factory that builds the su child command. Injectable for tests.
pub type CommandFactory = Arc<dyn Fn() -> Command + Send + Sync>;

struct ChannelState {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    reader: Option<tokio::task::JoinHandle<()>>,
    alive: bool,
    /// Pending response receiver for the in-flight request.
    pending: Option<OneshotSlot>,
    body: Vec<String>,
    current_id: u64,
}

/// In-flight response slot.
struct OneshotSlot {
    tx: Option<oneshot::Sender<ChannelResponse>>,
}

impl ChannelState {
    fn dead(&mut self) {
        self.alive = false;
        self.stdin = None;
        self.child = None;
        self.reader = None;
        self.pending = None;
        self.body.clear();
    }
}

/// Persistent Root shell channel. Cloning shares the same child process.
#[derive(Clone)]
pub struct RootChannel {
    factory: CommandFactory,
    state: Arc<Mutex<ChannelState>>,
    default_timeout: Duration,
}

impl RootChannel {
    /// Create a channel that spawns `su` (or the binary returned by `which su`).
    pub fn new() -> Self {
        let factory: CommandFactory = Arc::new(|| {
            let mut cmd = Command::new("su");
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            cmd
        });
        Self::with_factory(factory)
    }

    /// Create a channel with a custom command factory (used by tests).
    pub fn with_factory(factory: CommandFactory) -> Self {
        Self {
            factory,
            state: Arc::new(Mutex::new(ChannelState {
                child: None,
                stdin: None,
                reader: None,
                alive: false,
                pending: None,
                body: Vec::new(),
                current_id: 0,
            })),
            default_timeout: Duration::from_secs(15),
        }
    }

    /// Set the default per-request timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.default_timeout = timeout;
        self
    }

    /// Execute a shell script in the persistent root shell.
    ///
    /// The script runs to completion; merged output is returned. On timeout the
    /// request fails with [`FileEngineError::Cancelled`]; the channel itself is
    /// left alive for the next call.
    pub async fn exec(&self, script: &str) -> FileEngineResult<ChannelResponse> {
        self.exec_with_timeout(script, self.default_timeout).await
    }

    /// Execute a script with an explicit timeout.
    pub async fn exec_with_timeout(
        &self,
        script: &str,
        timeout: Duration,
    ) -> FileEngineResult<ChannelResponse> {
        let mut state = self.state.lock().await;
        if !state.alive {
            self.spawn_child(&mut state)?;
        }

        let id = state.current_id.wrapping_add(1);
        state.current_id = id;
        let (tx, rx) = oneshot::channel::<ChannelResponse>();
        state.pending = Some(OneshotSlot { tx: Some(tx) });
        state.body.clear();

        let stdin = state.stdin.as_mut().ok_or_else(|| {
            FileEngineError::ChannelClosed("root channel stdin closed".to_string())
        })?;

        let write_err = |e: std::io::Error| FileEngineError::ChannelClosed(e.to_string());
        stdin
            .write_all(format!("{}\n", begin_marker(id)).as_bytes())
            .await
            .map_err(write_err)?;
        stdin
            .write_all(format!("{script}\n").as_bytes())
            .await
            .map_err(write_err)?;
        stdin
            .write_all(format!("rc=$?\necho \"FEND::<{id}>::$rc\"\n").as_bytes())
            .await
            .map_err(write_err)?;
        stdin.flush().await.map_err(write_err)?;

        drop(state);

        let result = tokio::time::timeout(timeout, rx).await;
        let response = match result {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                let mut s = self.state.lock().await;
                s.dead();
                return Err(FileEngineError::ChannelClosed(
                    "root channel closed while awaiting response".to_string(),
                ));
            }
            Err(_) => return Err(FileEngineError::Cancelled),
        };

        if response.exit_code != 0 {
            // Distinguish EACCES/EPERM surfaced by the shell.
            if response.stdout.contains("Permission denied")
                || response.stdout.contains("Operation not permitted")
            {
                return Err(FileEngineError::PermissionDenied(format!(
                    "root command denied: {}",
                    response.stdout.trim()
                )));
            }
        }
        Ok(response)
    }

    fn spawn_child(&self, state: &mut MutexGuard<ChannelState>) -> FileEngineResult<()> {
        let mut child = (self.factory)()
            .spawn()
            .map_err(|e| FileEngineError::ToolUnavailable {
                tool: "su".to_string(),
                hint: format!("无法启动 Root 通道：{e}"),
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| FileEngineError::ChannelClosed("su has no stdin pipe".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| FileEngineError::ChannelClosed("su has no stdout pipe".to_string()))?;

        let reader_state = self.state.clone();
        let reader = tokio::task::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut s = reader_state.lock().await;
                if let Some(beg) = parse_begin(&line) {
                    s.current_id = beg;
                    s.body.clear();
                    continue;
                }
                if let Some((id, rc)) = parse_end(&line) {
                    if id == s.current_id {
                        let body = std::mem::take(&mut s.body);
                        if let Some(mut slot) = s.pending.take() {
                            if let Some(tx) = slot.tx.take() {
                                let _ = tx.send(ChannelResponse {
                                    stdout: body.join("\n"),
                                    exit_code: rc,
                                });
                            }
                        }
                    }
                    continue;
                }
                s.body.push(line);
            }
            let mut s = reader_state.lock().await;
            s.dead();
        });

        state.child = Some(child);
        state.stdin = Some(stdin);
        state.reader = Some(reader);
        state.alive = true;
        Ok(())
    }

    /// Whether the underlying su process is currently alive.
    pub async fn is_alive(&self) -> bool {
        self.state.lock().await.alive
    }
}

impl Default for RootChannel {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RootChannel {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.try_lock() {
            if let Some(mut child) = state.child.take() {
                drop(child.kill());
            }
            state.dead();
        }
    }
}

/// Elevated [`FsBackend`] backed by the persistent [`RootChannel`].
pub struct RootBackend {
    pub channel: RootChannel,
}

impl RootBackend {
    pub fn new(channel: RootChannel) -> Self {
        Self { channel }
    }
}

fn parse_records(stdout: &str) -> Vec<(String, String, u64, u64, u32, String)> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let mut fields = line.split('\u{1f}');
        let name = b64_decode_str(fields.next().unwrap_or_default());
        let kind = fields.next().unwrap_or_default().to_string();
        let size: u64 = fields.next().unwrap_or_default().parse().unwrap_or(0);
        let mtime: u64 = fields.next().unwrap_or_default().parse().unwrap_or(0);
        let mode: u32 = u32::from_str_radix(fields.next().unwrap_or("0"), 8).unwrap_or(0);
        let target = b64_decode_str(fields.next().unwrap_or_default());
        out.push((name, kind, size, mtime, mode, target));
    }
    out
}

#[async_trait]
impl FsBackend for RootBackend {
    async fn list_dir(&self, path: &str) -> FileEngineResult<Vec<FileEntry>> {
        let script = format!(
            "p={p}\ncd \"$p\" 2>/dev/null || exit 1\nfor f in \"$p\"/* \"$p\"/.[!.]*; do\n  [ -e \"$f\" ] || continue\n  base=\"$(basename \"$f\")\"\n  if [ -L \"$f\" ]; then k=L; t=$(readlink \"$f\"); else k=F; [ -d \"$f\" ] && k=D; fi\n  size=$(stat -c '%s' \"$f\" 2>/dev/null)\n  mtime=$(stat -c '%Y' \"$f\" 2>/dev/null)\n  mode=$(stat -c '%a' \"$f\" 2>/dev/null)\n  b64n=$(printf '%s' \"$base\" | base64)\n  b64t=$(printf '%s' \"${{t:-}}\" | base64)\n  echo \"$b64n\\x1f$k\\x1f$size\\x1f$mtime\\x1f$mode\\x1f$b64t\"\ndone",
            p = shell_quote(path),
        );
        let resp = self.channel.exec(&script).await?;
        let mut entries = Vec::new();
        for (name, kind, size, mtime, mode, target) in parse_records(&resp.stdout) {
            let is_hidden = name.starts_with('.');
            let entry_path = format!("{}/{}", path.trim_end_matches('/'), name);
            let entry = FileEntry {
                name,
                path: entry_path,
                kind: match kind.as_str() {
                    "D" => crate::fs_ops::EntryKind::Dir,
                    "L" => crate::fs_ops::EntryKind::Symlink,
                    _ => crate::fs_ops::EntryKind::File,
                },
                size,
                modified: Some(mtime),
                accessed: None,
                created: None,
                mode,
                readable: mode & 0o444 != 0,
                writable: mode & 0o222 != 0,
                executable: mode & 0o111 != 0,
                symlink_target: if target.is_empty() {
                    None
                } else {
                    Some(target)
                },
                is_hidden,
            };
            entries.push(entry);
        }
        crate::fs_ops::entry::sort_entries(&mut entries, SortOrder::NameAsc);
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> FileEngineResult<FileEntry> {
        let parent = std::path::Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".".to_string());
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let entries = self.list_dir(&parent).await?;
        entries
            .into_iter()
            .find(|e| e.name == name)
            .ok_or_else(|| FileEngineError::not_found(path))
    }

    async fn exists(&self, path: &str) -> FileEngineResult<bool> {
        let script = format!("test -e {p} || test -L {p}", p = shell_quote(path));
        let resp = self.channel.exec(&script).await?;
        Ok(resp.exit_code == 0)
    }

    async fn mkdir(&self, path: &str) -> FileEngineResult<()> {
        let script = format!("mkdir -p {}", shell_quote(path));
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::PermissionDenied(format!(
                "mkdir failed: {}",
                resp.stdout.trim()
            )));
        }
        Ok(())
    }

    async fn remove(&self, path: &str) -> FileEngineResult<()> {
        let script = format!("rm -rf -- {}", shell_quote(path));
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::PermissionDenied(format!(
                "remove failed: {}",
                resp.stdout.trim()
            )));
        }
        Ok(())
    }

    async fn copy(&self, src: &str, dest: &str) -> FileEngineResult<()> {
        let script = format!("cp -a {} {}", shell_quote(src), shell_quote(dest));
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::Toolchain(format!(
                "copy failed: {}",
                resp.stdout.trim()
            )));
        }
        Ok(())
    }

    async fn chmod(&self, path: &str, mode: u32) -> FileEngineResult<()> {
        let script = format!(
            "chmod {} {}",
            crate::privilege::protocol::mode_octal(mode),
            shell_quote(path)
        );
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::PermissionDenied(format!(
                "chmod failed: {}",
                resp.stdout.trim()
            )));
        }
        Ok(())
    }

    async fn chown(&self, path: &str, uid: u32, gid: u32) -> FileEngineResult<()> {
        let script = format!("chown {}:{} {}", uid, gid, shell_quote(path));
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::PermissionDenied(format!(
                "chown failed: {}",
                resp.stdout.trim()
            )));
        }
        Ok(())
    }

    async fn read_file(&self, path: &str) -> FileEngineResult<Vec<u8>> {
        let script = format!(
            "base64 -- {} 2>/dev/null || base64 {}",
            shell_quote(path),
            shell_quote(path)
        );
        let resp = self.channel.exec(&script).await?;
        if resp.exit_code != 0 {
            return Err(FileEngineError::not_found(path));
        }
        Ok(crate::privilege::protocol::b64_decode(resp.stdout.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    /// Fake `su`: a minimal protocol responder that forwards the request body
    /// and emits a real `FEND` marker with the carried id. It deliberately does
    /// not execute commands, so marker lines cannot be parsed as shell syntax.
    fn fake_su() -> CommandFactory {
        let responder = r#"while IFS= read -r l; do
  case "$l" in
    FBEG::*) echo "$l" ;;
    'echo "FEND::'*)
      rest=${l#*FEND::<}
      id=${rest%%>*}
      echo "FEND::<$id>::0" ;;
    *) echo "$l" ;;
  esac
done"#;
        Arc::new(move || {
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(responder);
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            cmd
        })
    }

    #[tokio::test]
    async fn channel_correlates_response_and_reuses_channel() {
        let channel = RootChannel::with_factory(fake_su()).with_timeout(Duration::from_secs(5));
        let resp = channel.exec("echo hello-from-root").await.unwrap();
        assert_eq!(resp.exit_code, 0);
        assert!(resp.stdout.contains("echo hello-from-root"));

        // Second request reuses the same persistent channel.
        let resp2 = channel.exec("echo second-round").await.unwrap();
        assert_eq!(resp2.exit_code, 0);
        assert!(resp2.stdout.contains("echo second-round"));
    }

    #[test]
    fn parse_records_decodes_special_filenames() {
        let name = "中文 空格 换行 😀.txt";
        let b64name = crate::privilege::protocol::b64_encode_str(name);
        let line = format!("{b64name}\u{1f}F\u{1f}4\u{1f}1700000000\u{1f}644\u{1f}");
        let records = parse_records(&line);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, name);
        assert_eq!(records[0].2, 4);
        assert_eq!(records[0].4, 0o644);
    }
}
