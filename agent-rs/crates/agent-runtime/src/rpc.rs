//! JSON-RPC 2.0 Unix socket server (line-delimited frames).
//!
//! Methods:
//! - `send_command` — params `{ "command": AgentCommand }`, result `CommandReply`.
//! - `get_snapshot` — result `SessionSnapshot`.
//! - `subscribe` — params `{ "sinceSeq"?: number }`; result `{ "lastSeq", "snapshot" }`,
//!   then every later event is pushed as a `event` notification carrying the `AgentEvent`.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, oneshot, Mutex};
use tokio::task::JoinHandle;

use agent_protocol::AgentCommand;

use crate::error::RuntimeError;
use crate::runtime::AgentSessionHandle;

/// Handle to the running RPC server.
pub struct RpcServerHandle {
    shutdown: oneshot::Sender<()>,
    join: JoinHandle<()>,
}

impl RpcServerHandle {
    /// Stop accepting connections and shut the server down.
    pub fn shutdown(self) {
        let _ = self.shutdown.send(());
        self.join.abort();
    }
}

/// Start serving on `socket_path`. Stale socket files are removed and the
/// socket is created with mode `0600`.
pub async fn serve(
    socket_path: PathBuf,
    handle: AgentSessionHandle,
) -> Result<RpcServerHandle, RuntimeError> {
    if socket_path.exists() {
        std::fs::remove_file(&socket_path)?;
    }
    if let Some(parent) = socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    let listener = UnixListener::bind(&socket_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
    }

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = Arc::new(handle);

    let join = tokio::spawn(async move {
        tokio::pin!(shutdown_rx);
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _)) => {
                            let h = handle.clone();
                            tokio::spawn(async move {
                                let _ = serve_connection(stream, h).await;
                            });
                        }
                        Err(_) => break,
                    }
                }
                _ = &mut shutdown_rx => break,
            }
        }
    });

    Ok(RpcServerHandle {
        shutdown: shutdown_tx,
        join,
    })
}

#[derive(Deserialize)]
struct RpcRequest {
    id: Option<Value>,
    method: String,
    params: Option<Value>,
}

type SharedWriter = Arc<Mutex<OwnedWriteHalf>>;

async fn serve_connection(
    stream: UnixStream,
    handle: Arc<AgentSessionHandle>,
) -> std::io::Result<()> {
    let (read, write) = stream.into_split();
    let writer: SharedWriter = Arc::new(Mutex::new(write));
    let mut reader = BufReader::new(read);
    let mut forwarder: Option<JoinHandle<()>> = None;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => {
                write_reply(
                    &writer,
                    &json!({"id": Value::Null, "error": {"code": -32602, "message": "invalid JSON"}}),
                )
                .await?;
                continue;
            }
        };

        let req: RpcRequest = match serde_json::from_value(request) {
            Ok(r) => r,
            Err(_) => {
                write_reply(
                    &writer,
                    &json!({"id": Value::Null, "error": {"code": -32602, "message": "invalid params"}}),
                )
                .await?;
                continue;
            }
        };

        match req.method.as_str() {
            "send_command" => {
                let cmd: AgentCommand = match req.params.and_then(|p| p.get("command").cloned()) {
                    Some(c) => match serde_json::from_value(c) {
                        Ok(c) => c,
                        Err(_) => {
                            write_reply(
                                &writer,
                                &error_reply(req.id.clone(), -32602, "invalid command"),
                            )
                            .await?;
                            continue;
                        }
                    },
                    None => {
                        write_reply(
                            &writer,
                            &error_reply(req.id.clone(), -32602, "missing command"),
                        )
                        .await?;
                        continue;
                    }
                };
                let reply = handle.send_command(cmd).await;
                write_reply(&writer, &json!({"id": req.id, "result": reply})).await?;
            }
            "get_snapshot" => {
                let snap = handle.snapshot().await;
                write_reply(&writer, &json!({"id": req.id, "result": snap})).await?;
            }
            "subscribe" => {
                let since = req
                    .params
                    .and_then(|p| p.get("sinceSeq").and_then(|v| v.as_u64()))
                    .unwrap_or(0);
                // Subscribe before snapshotting so events emitted in this gap are
                // held in the receiver's backlog and replayed below.
                let (rx, replay) = handle.events_since(since);
                let snap = handle.snapshot().await;
                write_reply(
                    &writer,
                    &json!({"id": req.id, "result": {"lastSeq": snap.last_event_seq, "snapshot": snap, "sinceSeq": since}}),
                )
                .await?;

                if let Some(previous) = forwarder.take() {
                    previous.abort();
                }
                forwarder = Some(tokio::spawn(forward_events(
                    writer.clone(),
                    rx,
                    since,
                    replay,
                )));
            }
            other => {
                write_reply(
                    &writer,
                    &error_reply(req.id.clone(), -32601, format!("unknown method: {other}")),
                )
                .await?;
            }
        }
    }

    if let Some(forwarder) = forwarder {
        forwarder.abort();
    }
    Ok(())
}

/// Replay events already retained for this subscriber, then stream live events.
/// Only events with `seq > since` are forwarded; duplicates and stale events
/// are filtered out by the caller's sequence check.
async fn forward_events(
    writer: SharedWriter,
    mut rx: broadcast::Receiver<agent_protocol::AgentEvent>,
    since: u64,
    replay: Vec<agent_protocol::AgentEvent>,
) {
    // Replay retained history captured before the live subscription opened.
    for event in replay {
        if event.seq > since {
            let _ = write_notification(&writer, "event", &event).await;
        }
    }

    while let Ok(event) = rx.recv().await {
        if event.seq > since {
            let _ = write_notification(&writer, "event", &event).await;
        }
    }
}

async fn write_reply(writer: &SharedWriter, body: &Value) -> std::io::Result<()> {
    let line = serde_json::to_string(body)?;
    let mut guard = writer.lock().await;
    guard.write_all(line.as_bytes()).await?;
    guard.write_all(b"\n").await?;
    guard.flush().await
}

async fn write_notification(
    writer: &SharedWriter,
    method: &str,
    event: &agent_protocol::AgentEvent,
) -> std::io::Result<()> {
    let body = json!({"method": method, "params": event});
    write_reply(writer, &body).await
}

fn error_reply(id: Option<Value>, code: i32, message: impl Into<String>) -> Value {
    json!({"id": id, "error": {"code": code, "message": message.into()}})
}
