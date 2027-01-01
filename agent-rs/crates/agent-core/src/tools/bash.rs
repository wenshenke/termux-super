//! `bash` default tool (design 6.1.1).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};

use bridge_api::{ShellOutput, ShellRequest};

use crate::accumulator::OutputAccumulator;
use crate::tools::{
    BashSettings, Tool, ToolContext, ToolInvocation, ToolResultPayload, ToolUpdate,
};

/// Maximum allowed timeout in seconds (design 6.1.1).
const MAX_TIMEOUT_SECS: u64 = 2_147_483;

/// The built-in `bash` tool.
pub struct BashTool;

impl BashTool {
    /// Build the tool declaration.
    pub fn declaration() -> crate::agent_protocol::ToolDeclaration {
        let parameters = json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command executed with `bash -c`." },
                "timeout": {
                    "type": "number",
                    "minimum": 0,
                    "maximum": MAX_TIMEOUT_SECS as f64,
                    "description": "Timeout in seconds. Default: no timeout.",
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory for this command. Updating it changes the session cwd.",
                },
            },
            "required": ["command"],
        });
        crate::agent_protocol::ToolDeclaration {
            name: "bash".to_string(),
            label: "Bash".to_string(),
            description: "在当前工作目录执行 bash 命令，返回合并的 stdout/stderr。输出截断为末尾 2000 行或 50 KiB（先到为准），截断时完整输出保存到临时文件并附路径。可选传 timeout（秒），默认无超时。跨命令切换目录请用 workdir 参数或绝对路径；同一命令内 `cd` 自然生效。".to_string(),
            prompt_snippet: Some("在 Termux shell 中执行命令，stdout/stderr 合并返回".to_string()),
            prompt_guidelines: vec![
                "bash: 跨命令切换目录请使用 workdir 参数或绝对路径，不要依赖上一条命令的 `cd`。".to_string(),
                "bash: 输出超长时只返回尾部窗口；需要完整日志时用返回的 fullOutputPath 配合 read 分段读取。".to_string(),
            ],
            parameters,
            exposure: crate::agent_protocol::ToolExposure::Core,
            default_active: true,
            execution_mode: crate::agent_protocol::ExecutionMode::Parallel,
            source: None,
        }
    }
}

#[async_trait]
impl Tool for BashTool {
    fn declaration(&self) -> crate::agent_protocol::ToolDeclaration {
        Self::declaration()
    }

    async fn execute(&self, invocation: ToolInvocation, ctx: &ToolContext) -> ToolResultPayload {
        let args = &invocation.arguments;
        let Some(command) = args.get("command").and_then(Value::as_str) else {
            return ToolResultPayload::error("`command` 必须是字符串。", None);
        };
        if command.trim().is_empty() {
            return ToolResultPayload::error("`command` 不能为空。", None);
        }

        let timeout_secs = match args.get("timeout") {
            None => None,
            Some(Value::Number(n)) => match n.as_f64() {
                Some(v) if v > 0.0 && v <= MAX_TIMEOUT_SECS as f64 => Some(v as u64),
                _ => {
                    return ToolResultPayload::error(
                        "`timeout` 必须是大于 0、不超过 2147483 的秒数。",
                        None,
                    )
                }
            },
            Some(_) => return ToolResultPayload::error("`timeout` 必须是数字。", None),
        };

        let settings = &ctx.bash;

        let resolved_workdir = match args.get("workdir").and_then(Value::as_str) {
            Some(workdir) if !workdir.is_empty() => {
                let path = resolve_path(workdir, &ctx.cwd, &settings.home);
                if !path.exists() {
                    return ToolResultPayload::error(
                        format!("工作目录不存在：{}", path.display()),
                        None,
                    );
                }
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                (ctx.cwd_setter)(canonical.to_string_lossy().into_owned());
                Some(canonical)
            }
            _ => Some(PathBuf::from(&ctx.cwd)),
        };

        let env = build_env(settings);
        let shell_path = settings.shell_path.clone();

        let full_command = if settings.command_prefix.trim().is_empty() {
            command.to_string()
        } else {
            format!("{} {}", settings.command_prefix.trim(), command)
        };

        let accumulator = Arc::new(std::sync::Mutex::new(OutputAccumulator::new(
            settings.temp_dir.clone().map(PathBuf::from),
        )));
        let last_emit = Arc::new(std::sync::Mutex::new(Instant::now()));
        let call_id = invocation.call_id.clone();
        let emitter = ctx.updates.clone();
        let acc_for_callback = accumulator.clone();
        let last_for_callback = last_emit.clone();

        let on_output: bridge_api::OutputCallback = Arc::new(move |chunk: &str| {
            if let Ok(mut acc) = acc_for_callback.lock() {
                acc.push(chunk);
            }
            // ~120ms throttle for the streaming partial-update event.
            let should_emit = match last_for_callback.lock() {
                Ok(mut last) => {
                    if last.elapsed() >= Duration::from_millis(120) {
                        *last = Instant::now();
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if should_emit {
                let preview = acc_for_callback
                    .lock()
                    .map(|acc| acc.preview())
                    .unwrap_or_default();
                emitter.emit(ToolUpdate {
                    call_id: call_id.clone(),
                    partial: json!({ "output": preview }),
                });
            }
        });

        let request = ShellRequest {
            command: full_command,
            workdir: resolved_workdir.map(|p| p.to_string_lossy().into_owned()),
            timeout_secs,
            env,
            shell_path,
            cancel: ctx.cancel.clone(),
        };

        let output: ShellOutput = match ctx.shell.run(request, on_output).await {
            Ok(o) => o,
            Err(e) => {
                return ToolResultPayload::error(format!("shell 执行失败：{e}"), None);
            }
        };

        let mut acc = accumulator.lock().unwrap();
        acc.finish();
        let preview = acc.preview();
        let truncated = acc.truncated();
        let full_path = acc.full_output_path();
        drop(acc);

        let wall_seconds = output.wall_time_ms as f64 / 1000.0;
        let mut text = String::new();
        text.push_str(&format!("exit code: {}\n", output.exit_code));
        text.push_str(&format!("wall time: {wall_seconds:.2}s\n"));

        if truncated {
            text.push_str("输出已截断（保留末尾 2000 行 / 50 KiB）。");
            if let Some(path) = &full_path {
                text.push_str(&format!(
                    "完整输出已保存到 {}，可用 read 工具按 offset 分段读取。\n",
                    path.display()
                ));
            }
        }
        if let Some(warning) = &output.background_warning {
            text.push_str(warning);
            text.push('\n');
        }
        if output.timed_out {
            text.push_str(&format!(
                "命令超时（timeout={} 秒），进程组已被终止。",
                timeout_secs.unwrap_or(0)
            ));
        }
        if output.cancelled {
            text.push_str("命令已被取消，进程组已被终止。");
        }
        text.push_str("\n--- output ---\n");
        text.push_str(&preview);

        let mut details = json!({
            "exitCode": output.exit_code,
            "wallTimeSeconds": wall_seconds,
            "truncated": truncated,
            "output": preview,
        });
        if let Some(path) = &full_path {
            details["fullOutputPath"] = json!(path.to_string_lossy().into_owned());
        }

        let is_error = !output.success;
        ToolResultPayload {
            content: vec![crate::agent_protocol::ToolResultContent::Text { text }],
            details: Some(details),
            is_error,
            terminate: false,
        }
    }
}

fn resolve_path(workdir: &str, cwd: &str, home: &Option<String>) -> PathBuf {
    let trimmed = workdir.strip_prefix('@').unwrap_or(workdir);
    let expanded = match trimmed.strip_prefix("~") {
        Some(rest) => {
            let home_dir = home
                .clone()
                .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/".into()));
            PathBuf::from(home_dir).join(rest.trim_start_matches('/'))
        }
        None => PathBuf::from(trimmed),
    };
    if expanded.is_absolute() {
        expanded
    } else {
        PathBuf::from(cwd).join(expanded)
    }
}

fn build_env(settings: &BashSettings) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();

    // Detect a real Termux prefix: an explicit non-empty PREFIX that exists,
    // otherwise the standard Termux install location. On a non-Termux host the
    // Termux-only PATH/LD_LIBRARY_PATH would not resolve system tools, so fall
    // back to standard host paths.
    let explicit_prefix = std::env::var("PREFIX").ok().filter(|p| !p.is_empty());
    let termux_prefix = explicit_prefix.unwrap_or_else(|| "/data/data/com.termux/files/usr".into());
    let is_termux = std::path::Path::new(&termux_prefix).exists();

    let home = settings
        .home
        .clone()
        .or_else(|| std::env::var("HOME").ok())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "/data/data/com.termux/files/home".into());

    if is_termux {
        env.insert("PREFIX".into(), termux_prefix.clone());
        env.insert(
            "PATH".into(),
            format!("{termux_prefix}/bin:{termux_prefix}/bin/applets:/system/bin:/system/xbin"),
        );
        env.insert("LD_LIBRARY_PATH".into(), format!("{termux_prefix}/lib"));
        env.insert("TMPDIR".into(), format!("{termux_prefix}/tmp"));
        env.insert("TMP".into(), format!("{termux_prefix}/tmp"));
        env.insert("TEMP".into(), format!("{termux_prefix}/tmp"));
        env.insert("ANDROID_DATA".into(), "/data".into());
        env.insert("ANDROID_ROOT".into(), "/system".into());
        env.insert("ANDROID_ART_ROOT".into(), "/apex/com.android.art".into());
        env.insert("ANDROID_I18N_ROOT".into(), "/apex/com.android.i18n".into());
        env.insert(
            "ANDROID_TZDATA_ROOT".into(),
            "/apex/com.android.tzdata".into(),
        );
        env.insert("SHELL".into(), format!("{termux_prefix}/bin/bash"));
    } else {
        env.insert(
            "PATH".into(),
            "/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin".into(),
        );
        if let Ok(tmp) = std::env::var("TMPDIR") {
            env.insert("TMPDIR".into(), tmp);
        }
    }

    env.insert("HOME".into(), home);
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("LANG".into(), "C.UTF-8".into());
    env.insert("COLORTERM".into(), "truecolor".into());

    for (key, value) in &settings.extra_env {
        env.insert(key.clone(), value.clone());
    }
    if settings.expose_session_env {
        for (key, value) in &settings.session_env {
            env.insert(key.clone(), value.clone());
        }
    }
    env
}
