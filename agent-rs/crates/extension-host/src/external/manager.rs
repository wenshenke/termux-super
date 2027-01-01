//! External subprocess extension manager (design 6.2.3).

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dashmap::DashMap;
use futures::future::BoxFuture;
use serde_json::Value;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{oneshot, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use walkdir::WalkDir;

use agent_core::tools::{Tool, ToolContext, ToolInvocation, ToolUpdate, UpdateEmitter};
use agent_protocol::ToolDeclaration;

use super::protocol::{
    EntrySpec, ExtensionManifest, ExternalCommandDecl, IncomingMessage, InitializeResult,
    OutNotification, OutRequest, ToolCallResult, ToolUpdateParams,
};
use crate::error::{ExtensionError, ExtensionResult};
use crate::services::{CommandAction, HostServices};

/// Configuration for the external extension manager.
#[derive(Debug, Clone)]
pub struct ExternalConfig {
    /// Directory scanned for `<dir>/extension.json` manifests.
    pub root_dir: PathBuf,
    /// Extra environment inherited by every extension subprocess.
    pub env: BTreeMap<String, String>,
    /// Explicit interpreter for `.py` entry scripts; `None` resolves `python3`.
    pub python_bin: Option<String>,
}

impl Default for ExternalConfig {
    fn default() -> Self {
        let home =
            std::env::var("HOME").unwrap_or_else(|_| "/data/data/com.termux/files/home".into());
        Self {
            root_dir: PathBuf::from(home).join(".pi-agent/extensions"),
            env: BTreeMap::new(),
            python_bin: None,
        }
    }
}

/// Runtime status of one external extension.
#[derive(Debug, Clone)]
pub enum ExternalStatus {
    Online,
    Offline { restarts: u32, max_restarts: u32 },
    Disabled,
}

/// Read-only status snapshot returned to the runtime / UI.
#[derive(Debug, Clone)]
pub struct ExternalStatusInfo {
    pub name: String,
    pub status: String,
    pub tools: Vec<String>,
    pub enabled: bool,
}

struct PendingCall {
    tx: oneshot::Sender<Value>,
    updates: Option<UpdateEmitter>,
}

struct ManagedEntry {
    name: String,
    dir: PathBuf,
    manifest: ExtensionManifest,
    status: Arc<RwLock<ExternalStatus>>,
    shutdown: CancellationToken,
    child: Arc<Mutex<Option<Arc<Child>>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    write: Arc<Mutex<()>>,
    pending: Arc<Mutex<HashMap<String, PendingCall>>>,
    subscribe: Arc<RwLock<Vec<String>>>,
    tools: Arc<RwLock<Vec<ToolDeclaration>>>,
    proxies: Arc<Mutex<Vec<Arc<dyn Tool>>>>,
    read_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    restart_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
}

impl ManagedEntry {
    fn new(manifest: ExtensionManifest, dir: PathBuf) -> Self {
        Self {
            name: manifest.name.clone(),
            dir,
            manifest,
            status: Arc::new(RwLock::new(ExternalStatus::Offline {
                restarts: 0,
                max_restarts: 0,
            })),
            shutdown: CancellationToken::new(),
            child: Arc::new(Mutex::new(None)),
            stdin: Arc::new(Mutex::new(None)),
            write: Arc::new(Mutex::new(())),
            pending: Arc::new(Mutex::new(HashMap::new())),
            subscribe: Arc::new(RwLock::new(Vec::new())),
            tools: Arc::new(RwLock::new(Vec::new())),
            proxies: Arc::new(Mutex::new(Vec::new())),
            read_task: Arc::new(Mutex::new(None)),
            restart_task: Arc::new(Mutex::new(None)),
        }
    }

    async fn set_status(&self, status: ExternalStatus) {
        *self.status.write().await = status;
    }
}

/// Proxy tool backed by an external subprocess extension.
struct ExternalProxyTool {
    manager: Arc<ExternalExtensionManager>,
    declaration: ToolDeclaration,
}

#[async_trait]
impl Tool for ExternalProxyTool {
    fn declaration(&self) -> ToolDeclaration {
        self.declaration.clone()
    }

    async fn execute(
        &self,
        invocation: ToolInvocation,
        ctx: &ToolContext,
    ) -> agent_protocol::ToolResultPayload {
        self.manager
            .invoke(&self.declaration.name, invocation, ctx)
            .await
    }
}

/// Drives every discovered external extension subprocess.
pub struct ExternalExtensionManager {
    config: ExternalConfig,
    services: Arc<HostServices>,
    managed: Arc<DashMap<String, Arc<ManagedEntry>>>,
    tool_to_ext: Arc<DashMap<String, String>>,
    command_to_ext: Arc<DashMap<String, String>>,
}

impl ExternalExtensionManager {
    pub fn new(config: ExternalConfig, services: Arc<HostServices>) -> Self {
        Self {
            config,
            services,
            managed: Arc::new(DashMap::new()),
            tool_to_ext: Arc::new(DashMap::new()),
            command_to_ext: Arc::new(DashMap::new()),
        }
    }

    /// Proxy tools registered by external extensions, drained once after
    /// [`discover_and_initialize`](Self::discover_and_initialize) so the host
    /// can register them against its owned registry.
    pub fn drain_proxies(&self) -> Vec<Arc<dyn Tool>> {
        let mut out = Vec::new();
        for entry in self.managed.iter() {
            out.extend(entry.proxies.blocking_lock().drain(..));
        }
        out
    }

    /// Scan the extensions root and handshake every enabled manifest.
    pub fn discover_and_initialize(self: Arc<Self>) -> BoxFuture<'static, ExtensionResult<()>> {
        Box::pin(async move {
            let root = &self.config.root_dir;
            if !root.exists() {
                return Ok(());
            }
            let mut dirs: Vec<PathBuf> = Vec::new();
            for entry in WalkDir::new(root).max_depth(2).into_iter().flatten() {
                if entry.file_type().is_dir() && entry.path().join("extension.json").exists() {
                    dirs.push(entry.path().to_path_buf());
                }
            }

            for dir in dirs {
                let manifest: ExtensionManifest =
                    match fs::read_to_string(dir.join("extension.json"))
                        .map_err(|e| {
                            ExtensionError::External(dir.display().to_string(), e.to_string())
                        })
                        .and_then(|text| {
                            serde_json::from_str(&text).map_err(|e| {
                                ExtensionError::External(dir.display().to_string(), e.to_string())
                            })
                        }) {
                        Ok(m) => m,
                        Err(e) => {
                            self.services.emit_error(e.to_string());
                            continue;
                        }
                    };
                if manifest.enabled == Some(false) {
                    continue;
                }
                let max_restarts = manifest.max_restarts;
                let entry = Arc::new(ManagedEntry::new(manifest, dir));
                entry
                    .set_status(ExternalStatus::Offline {
                        restarts: 0,
                        max_restarts,
                    })
                    .await;
                self.managed.insert(entry.name.clone(), entry.clone());

                if let Err(e) = self.clone().spawn_and_handshake(entry.clone()).await {
                    self.services.emit_error(e.to_string());
                    entry
                        .set_status(ExternalStatus::Offline {
                            restarts: 0,
                            max_restarts,
                        })
                        .await;
                }
            }
            Ok(())
        })
    }

    /// Invoke an external extension tool.
    pub async fn invoke(
        &self,
        tool_name: &str,
        invocation: ToolInvocation,
        ctx: &ToolContext,
    ) -> agent_protocol::ToolResultPayload {
        let Some(ext_name) = self.tool_to_ext.get(tool_name).map(|v| v.clone()) else {
            return agent_protocol::ToolResultPayload::error(
                format!("tool '{tool_name}' is not registered"),
                None,
            );
        };
        let Some(entry) = self.managed.get(&ext_name).map(|v| v.clone()) else {
            return agent_protocol::ToolResultPayload::error(
                format!("extension '{ext_name}' is not loaded"),
                None,
            );
        };
        match entry.status.read().await.clone() {
            ExternalStatus::Disabled => {
                return agent_protocol::ToolResultPayload::error(
                    format!("extension '{ext_name}' is disabled"),
                    None,
                );
            }
            ExternalStatus::Offline { .. } => {
                return agent_protocol::ToolResultPayload::error(
                    format!("extension '{ext_name}' is offline"),
                    None,
                );
            }
            ExternalStatus::Online => {}
        }

        let call_id = invocation.call_id.clone();
        let params = serde_json::json!({
            "toolName": tool_name,
            "arguments": invocation.arguments,
            "cwd": ctx.cwd,
        });
        match self
            .call_request(
                &entry,
                &call_id,
                "tool_call",
                params,
                Some(ctx.updates.clone()),
                entry.manifest.timeout_ms,
            )
            .await
        {
            Ok(result) => agent_protocol::ToolResultPayload::from(result),
            Err(e) => agent_protocol::ToolResultPayload::error(e.to_string(), None),
        }
    }

    /// Whether a slash command is owned by an external extension.
    pub fn has_command(&self, name: &str) -> bool {
        self.command_to_ext.contains_key(name)
    }

    /// Invoke an external extension slash command.
    pub async fn invoke_command(&self, name: &str, args: &str) -> CommandAction {
        let Some(ext_name) = self.command_to_ext.get(name).map(|v| v.clone()) else {
            return CommandAction::Notify(format!("unknown command '/{name}'"));
        };
        let Some(entry) = self.managed.get(&ext_name).map(|v| v.clone()) else {
            return CommandAction::Notify(format!("extension '{ext_name}' is not loaded"));
        };
        match entry.status.read().await.clone() {
            ExternalStatus::Disabled => {
                return CommandAction::Notify(format!("extension '{ext_name}' is disabled"))
            }
            ExternalStatus::Offline { .. } => {
                return CommandAction::Notify(format!("extension '{ext_name}' is offline"))
            }
            ExternalStatus::Online => {}
        }
        let params = serde_json::json!({ "name": name, "args": args });
        match self
            .call_command(
                &entry,
                &format!("cmd-{name}"),
                params,
                entry.manifest.timeout_ms,
            )
            .await
        {
            Ok(action) => action,
            Err(_) => CommandAction::Notify(format!("command '/{name}' failed")),
        }
    }

    /// Manually restart one extension.
    pub async fn restart(self: Arc<Self>, name: &str) -> ExtensionResult<()> {
        let entry = self
            .managed
            .get(name)
            .map(|v| v.clone())
            .ok_or_else(|| ExtensionError::External(name.into(), "unknown extension".into()))?;
        self.kill_child(&entry).await;
        let max = entry.manifest.max_restarts;
        entry
            .set_status(ExternalStatus::Offline {
                restarts: 0,
                max_restarts: max,
            })
            .await;
        self.clone().spawn_and_handshake(entry).await
    }

    /// Disable an extension: kill its subprocess; its tools/commands error out.
    pub async fn disable(&self, name: &str) -> ExtensionResult<()> {
        let entry = self
            .managed
            .get(name)
            .map(|v| v.clone())
            .ok_or_else(|| ExtensionError::External(name.into(), "unknown extension".into()))?;
        self.kill_child(&entry).await;
        entry.set_status(ExternalStatus::Disabled).await;
        Ok(())
    }

    /// Snapshot every managed extension's status.
    pub async fn status(&self) -> Vec<ExternalStatusInfo> {
        let mut out = Vec::new();
        for entry in self.managed.iter() {
            let status = entry.status.read().await.clone();
            let tools: Vec<String> = entry
                .tools
                .read()
                .await
                .iter()
                .map(|d| d.name.clone())
                .collect();
            out.push(ExternalStatusInfo {
                name: entry.name.clone(),
                status: status_str(&status),
                tools,
                enabled: !matches!(status, ExternalStatus::Disabled),
            });
        }
        out
    }

    /// Forward an internal event to extensions that subscribed to it.
    pub async fn notify_event(&self, event: &str, payload: Value) {
        for entry in self.managed.iter() {
            let subscribed = entry.subscribe.read().await.iter().any(|e| e == event);
            if subscribed {
                let params = serde_json::json!({ "event": event, "payload": payload });
                let _ = self.send_notification(&entry, "event", params).await;
            }
        }
    }

    /// Shut down every extension subprocess.
    pub async fn dispose(&self) {
        for entry in self.managed.iter() {
            entry.shutdown.cancel();
            let _ = self
                .send_notification(&entry, "shutdown", Value::Null)
                .await;
            self.kill_child(&entry).await;
            if let Some(task) = entry.read_task.lock().await.take() {
                task.abort();
            }
            if let Some(task) = entry.restart_task.lock().await.take() {
                task.abort();
            }
        }
    }

    // ---- internals -------------------------------------------------------

    fn spawn_and_handshake(
        self: Arc<Self>,
        entry: Arc<ManagedEntry>,
    ) -> BoxFuture<'static, ExtensionResult<()>> {
        Box::pin(async move {
            let (program, args) = self.resolve_entry(&entry)?;
            let program = self.resolve_program(&program);

            let mut cmd = Command::new(&program);
            cmd.args(&args);
            cmd.current_dir(&entry.dir);
            for (k, v) in &self.config.env {
                cmd.env(k, v);
            }
            for (k, v) in &entry.manifest.env {
                cmd.env(k, env_value(v));
            }
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;

            let stderr = child.stderr.take();
            let stdin = child.stdin.take();
            let log_path = self
                .config
                .root_dir
                .join("extension-logs")
                .join(format!("{}.log", entry.name));
            tokio::spawn(async move { stream_stderr(stderr, log_path).await });

            let stdout = child.stdout.take().ok_or_else(|| {
                ExtensionError::External(entry.name.clone(), "stdout unavailable".into())
            })?;
            *entry.stdin.lock().await = stdin;
            let read_task = tokio::spawn(self.clone().read_loop(entry.clone(), stdout));
            *entry.read_task.lock().await = Some(read_task);

            let init_params = serde_json::json!({
                "hostVersion": env!("CARGO_PKG_VERSION"),
                "protocol": "pi-agent-stdio/1",
                "sessionCwd": std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            });
            let (tx, rx) = oneshot::channel();
            entry
                .pending
                .lock()
                .await
                .insert("1".to_string(), PendingCall { tx, updates: None });
            self.send_request_id(&entry, "1", "initialize", init_params)
                .await?;
            let response =
                tokio::time::timeout(Duration::from_millis(entry.manifest.timeout_ms), rx)
                    .await
                    .map_err(|_| {
                        ExtensionError::External(entry.name.clone(), "handshake timed out".into())
                    })?
                    .map_err(|_| {
                        ExtensionError::External(entry.name.clone(), "handshake closed".into())
                    })?;
            let init: InitializeResult = serde_json::from_value(response)
                .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;

            *entry.subscribe.write().await = init.events;

            for decl in init.tools {
                let declaration = decl.into_declaration(&entry.name);
                let proxy = Arc::new(ExternalProxyTool {
                    manager: self.clone(),
                    declaration: declaration.clone(),
                });
                entry.tools.write().await.push(declaration.clone());
                entry.proxies.lock().await.push(proxy);
                self.tool_to_ext
                    .insert(declaration.name.clone(), entry.name.clone());
            }
            for command in init.commands {
                self.command_to_ext
                    .insert(command.name.clone(), entry.name.clone());
                let _: ExternalCommandDecl = command;
            }

            *entry.child.lock().await = Some(Arc::new(child));
            entry.set_status(ExternalStatus::Online).await;
            Ok(())
        })
    }

    async fn call_request(
        &self,
        entry: &Arc<ManagedEntry>,
        call_id: &str,
        method: &str,
        params: Value,
        updates: Option<UpdateEmitter>,
        timeout_ms: u64,
    ) -> Result<ToolCallResult, ExtensionError> {
        let (tx, rx) = oneshot::channel();
        entry
            .pending
            .lock()
            .await
            .insert(call_id.to_string(), PendingCall { tx, updates });
        self.send_request_id(entry, call_id, method, params).await?;
        let timeout = Duration::from_millis(timeout_ms);
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(value)) => {
                let parsed: ToolCallResult = serde_json::from_value(value)
                    .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
                Ok(parsed)
            }
            _ => {
                entry.pending.lock().await.remove(call_id);
                let _ = self
                    .send_notification(entry, "cancel", serde_json::json!({ "callId": call_id }))
                    .await;
                self.kill_child(entry).await;
                Err(ExtensionError::External(
                    entry.name.clone(),
                    "tool call timed out".into(),
                ))
            }
        }
    }

    async fn call_command(
        &self,
        entry: &Arc<ManagedEntry>,
        call_id: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<CommandAction, ExtensionError> {
        let (tx, rx) = oneshot::channel();
        entry
            .pending
            .lock()
            .await
            .insert(call_id.to_string(), PendingCall { tx, updates: None });
        self.send_request_id(entry, call_id, "command_call", params)
            .await?;
        let timeout = Duration::from_millis(timeout_ms);
        let value = tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| ExtensionError::External(entry.name.clone(), "command timed out".into()))?
            .map_err(|_| ExtensionError::External(entry.name.clone(), "command closed".into()))?;
        let action = value
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("noop")
            .to_string();
        let text = value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(match action.as_str() {
            "notify" => CommandAction::Notify(text),
            "insert_prompt" => CommandAction::InsertPrompt(text),
            _ => CommandAction::Noop,
        })
    }

    fn read_loop(
        self: Arc<Self>,
        entry: Arc<ManagedEntry>,
        stdout: ChildStdout,
    ) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let reader = BufReader::new(stdout);
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let msg: IncomingMessage = match serde_json::from_str(&line) {
                    Ok(m) => m,
                    Err(e) => {
                        tracing::warn!(extension = %entry.name, error = %e, "bad line from external extension");
                        continue;
                    }
                };
                if let Some(method) = msg.method {
                    if method == "tool_update" {
                        if let Ok(params) = serde_json::from_value::<ToolUpdateParams>(
                            msg.params.unwrap_or(Value::Null),
                        ) {
                            if let Some(pending) = entry.pending.lock().await.get(&params.call_id) {
                                if let Some(updates) = &pending.updates {
                                    updates.emit(ToolUpdate {
                                        call_id: params.call_id.clone(),
                                        partial: params.partial.clone(),
                                    });
                                }
                            }
                            self.services.events.emit(
                                agent_protocol::AgentEventPayload::ToolExecutionUpdate {
                                    tool_call_id: params.call_id,
                                    tool_name: params.tool_name.unwrap_or_default(),
                                    partial_result: params.partial,
                                },
                            );
                        }
                    }
                    continue;
                }
                if let Some(id) = msg.id {
                    let id = match id {
                        Value::String(s) => s,
                        other => other.to_string(),
                    };
                    if let Some(result) = msg.result {
                        if let Some(pending) = entry.pending.lock().await.remove(&id) {
                            let _ = pending.tx.send(result);
                        }
                    }
                }
            }
            self.handle_crash(entry).await;
        })
    }

    fn handle_crash(self: Arc<Self>, entry: Arc<ManagedEntry>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let status = entry.status.read().await.clone();
            if matches!(status, ExternalStatus::Disabled) {
                return;
            }
            let (restarts, max) = match status {
                ExternalStatus::Offline {
                    restarts,
                    max_restarts,
                } => (restarts, max_restarts),
                _ => (0, entry.manifest.max_restarts),
            };
            let next_restarts = restarts + 1;
            entry
                .set_status(ExternalStatus::Offline {
                    restarts: next_restarts,
                    max_restarts: max,
                })
                .await;
            self.services.emit_error(format!(
                "external extension '{}' exited unexpectedly",
                entry.name
            ));
            if next_restarts >= max {
                self.services.emit_error(format!(
                    "external extension '{}' exhausted its restart budget",
                    entry.name
                ));
                return;
            }
            let backoff = Duration::from_millis(entry.manifest.restart_backoff_ms);
            let entry_for_task = entry.clone();
            let restart_task = tokio::spawn(async move {
                tokio::time::sleep(backoff).await;
                let _ = self.clone().spawn_and_handshake(entry_for_task).await;
            });
            *entry.restart_task.lock().await = Some(restart_task);
        })
    }

    async fn send_request_id(
        &self,
        entry: &Arc<ManagedEntry>,
        id: &str,
        method: &str,
        params: Value,
    ) -> ExtensionResult<()> {
        let mut stdin = entry.stdin.lock().await;
        let Some(stdin) = stdin.as_mut() else {
            return Err(ExtensionError::External(
                entry.name.clone(),
                "not running".into(),
            ));
        };
        let message = OutRequest {
            jsonrpc: "2.0",
            id: Value::String(id.to_string()),
            method: method.to_string(),
            params,
        };
        let line = serde_json::to_string(&message)
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        let _guard = entry.write.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        Ok(())
    }

    async fn send_notification(
        &self,
        entry: &Arc<ManagedEntry>,
        method: &str,
        params: Value,
    ) -> ExtensionResult<()> {
        let mut stdin = entry.stdin.lock().await;
        let Some(stdin) = stdin.as_mut() else {
            return Ok(());
        };
        let message = OutNotification {
            jsonrpc: "2.0",
            method: method.to_string(),
            params,
        };
        let line = serde_json::to_string(&message)
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        let _guard = entry.write.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|e| ExtensionError::External(entry.name.clone(), e.to_string()))?;
        Ok(())
    }

    fn resolve_entry(&self, entry: &ManagedEntry) -> ExtensionResult<(String, Vec<String>)> {
        let Some(spec) = entry.manifest.entry.as_ref() else {
            return Err(ExtensionError::External(
                entry.name.clone(),
                "missing `entry` in manifest".into(),
            ));
        };
        match spec {
            EntrySpec::Script(script) => {
                let path = entry.dir.join(script);
                if script.ends_with(".py") {
                    let py = self
                        .config
                        .python_bin
                        .clone()
                        .unwrap_or_else(|| "python3".into());
                    Ok((py, vec![path.to_string_lossy().into()]))
                } else {
                    Ok((path.to_string_lossy().into(), vec![]))
                }
            }
            EntrySpec::Command { command, args } => {
                Ok((command.clone(), args.clone().unwrap_or_default()))
            }
        }
    }

    fn resolve_program(&self, program: &str) -> String {
        if program.contains('/') {
            return program.to_string();
        }
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let candidate = dir.join(program);
                if candidate.exists() {
                    return candidate.to_string_lossy().into_owned();
                }
            }
        }
        let fallback = format!("/opt/python3.12/bin/{program}");
        if Path::new(&fallback).exists() {
            return fallback;
        }
        program.to_string()
    }

    async fn kill_child(&self, entry: &Arc<ManagedEntry>) {
        let mut guard = entry.child.lock().await;
        if let Some(child) = guard.take() {
            if let Ok(mut child) = Arc::try_unwrap(child) {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
        }
        entry.stdin.lock().await.take();
    }
}

fn status_str(status: &ExternalStatus) -> String {
    match status {
        ExternalStatus::Online => "online".to_string(),
        ExternalStatus::Offline { .. } => "offline".to_string(),
        ExternalStatus::Disabled => "disabled".to_string(),
    }
}

fn env_value(value: &Value) -> String {
    value
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| value.to_string())
}

async fn stream_stderr(stderr: Option<ChildStderr>, log_path: PathBuf) {
    let Some(stderr) = stderr else {
        return;
    };
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    else {
        return;
    };
    let reader = BufReader::new(stderr);
    let mut lines = reader.lines();
    let mut writer = file;
    while let Ok(Some(line)) = lines.next_line().await {
        let _ = writeln!(writer, "{line}");
    }
}
