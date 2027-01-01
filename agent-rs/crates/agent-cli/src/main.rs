//! Headless CLI entry point for the agent runtime.

use std::sync::Arc;

use agent_core::LocalShellRunner;
use agent_protocol::{
    AgentCommand, AgentEventPayload, AssistantContent, ToolResultContent, UiMessage, UserContent,
};
use agent_runtime::{
    registry_from_config, AgentRuntime, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;

use agent_cli::{parse_cli, usage};

fn build_options(
    home: Option<std::path::PathBuf>,
    cwd: Option<String>,
    session: Option<std::path::PathBuf>,
) -> Result<RuntimeOptions, String> {
    let paths = AgentPaths::from_home(home.as_deref());
    let config = session_store::config::ConfigStore::with_paths(paths.clone())
        .map_err(|e| format!("读取本地配置失败：{e}"))?;
    let models = registry_from_config(&config).map_err(|e| format!("模型后端初始化失败：{e}"))?;

    let default_cwd = match cwd {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::env::current_dir().map_err(|e| format!("无法确定当前目录：{e}"))?,
    };

    let bridges = HostBridges {
        shell: Arc::new(LocalShellRunner),
        terminal: Arc::new(UnsupportedTerminalBridge),
        browser: Arc::new(UnsupportedBrowserBridge),
        files_ui: Arc::new(UnsupportedFilesUiBridge),
    };

    Ok(RuntimeOptions {
        paths,
        bridges,
        models,
        bundled_skills_dir: None,
        external_extensions_dir: None,
        default_cwd,
        initial_session_file: session,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    })
}

fn render_human(event: &agent_protocol::AgentEvent) -> String {
    match &event.payload {
        AgentEventPayload::AgentStart => "· 会话开始".to_string(),
        AgentEventPayload::AgentEnd { .. } => "· 会话结束".to_string(),
        AgentEventPayload::TurnStart { turn_index } => format!("· 第 {turn_index} 轮开始"),
        AgentEventPayload::TurnEnd { .. } => "· 本轮结束".to_string(),
        AgentEventPayload::MessageStart { message } => render_message("开始", message),
        AgentEventPayload::MessageUpdate { message, .. } => render_message("更新", message),
        AgentEventPayload::MessageEnd { message } => render_message("完成", message),
        AgentEventPayload::ToolExecutionStart {
            tool_name, args, ..
        } => format!("⚙ 调用工具 {tool_name}：{args}"),
        AgentEventPayload::ToolExecutionUpdate {
            tool_name,
            partial_result,
            ..
        } => format!("⚙ {tool_name} 进度：{partial_result}"),
        AgentEventPayload::ToolExecutionEnd {
            tool_name, result, ..
        } => format!("⚙ {tool_name} 完成：{}", tool_text(result)),
        AgentEventPayload::CompactionStart { reason } => {
            format!("· 上下文压缩开始（{:?}）", reason)
        }
        AgentEventPayload::CompactionEnd {
            summary,
            tokens_before,
            tokens_after,
            error,
        } => match error {
            Some(err) => format!("· 上下文压缩失败：{err}"),
            None => format!(
                "· 上下文压缩完成（{} → {}）：{}",
                tokens_before.unwrap_or(0),
                tokens_after.unwrap_or(0),
                summary.clone().unwrap_or_default()
            ),
        },
        AgentEventPayload::QueueChanged {
            steering,
            follow_up,
        } => format!("· 队列：引导 {steering:?}，跟进 {follow_up:?}"),
        AgentEventPayload::ModelChanged { provider, model_id } => {
            format!("· 模型切换：{provider}/{model_id}")
        }
        AgentEventPayload::ThinkingLevelChanged { level } => format!("· 思考级别：{level:?}"),
        AgentEventPayload::ActiveToolsChanged { active_tools } => {
            format!("· 激活工具：{active_tools:?}")
        }
        AgentEventPayload::SessionChanged {
            session_id,
            session_file_path,
            ..
        } => format!(
            "· 会话切换：{session_id} ({})",
            session_file_path.clone().unwrap_or_default()
        ),
        AgentEventPayload::TreeChanged { leaf_id, branches } => {
            format!("· 会话树：叶子 {leaf_id}，分支 {branches:?}")
        }
        AgentEventPayload::ExtensionUiNotice {
            source,
            text,
            level,
        } => {
            format!("· [{level:?}] {source}：{text}")
        }
        AgentEventPayload::ExtensionStatusChanged {
            extension_name,
            key,
            text,
        } => format!("· {extension_name}/{key}：{text}"),
        AgentEventPayload::UiPromptRequest {
            prompt_id,
            kind,
            title,
            ..
        } => format!("· 扩展请求输入 [{kind:?}] {title}（prompt_id={prompt_id}）"),
        AgentEventPayload::Error { scope, message } => format!("✗ 错误（{scope:?}）：{message}"),
    }
}

fn ui_text(message: &UiMessage) -> String {
    match message {
        UiMessage::User { content, .. } => content
            .iter()
            .filter_map(UserContent::as_text)
            .collect::<Vec<_>>()
            .join("\n"),
        UiMessage::Assistant { content, .. } => content
            .iter()
            .filter_map(AssistantContent::text_of)
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn tool_text(result: &agent_protocol::ToolResultPayload) -> String {
    result
        .content
        .iter()
        .filter_map(|c| match c {
            ToolResultContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_message(stage: &str, message: &UiMessage) -> String {
    let text = ui_text(message);
    if text.is_empty() {
        format!("· 消息{stage}")
    } else {
        format!("· 消息{stage}：{text}")
    }
}

#[tokio::main]
async fn main() {
    let usage_text = usage();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse_cli(args) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("参数错误：{e}\n用法：{usage_text}");
            std::process::exit(2);
        }
    };

    if cli.help {
        println!("用法：{usage_text}");
        return;
    }

    let options = match build_options(cli.home, cli.cwd, cli.session) {
        Ok(options) => options,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    let runtime = match AgentRuntime::new(options) {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("运行时初始化失败：{e}");
            std::process::exit(1);
        }
    };
    let handle = runtime.handle();

    if let Some(socket) = cli.rpc {
        match agent_runtime::rpc::serve(socket, handle).await {
            Ok(server) => {
                tokio::signal::ctrl_c().await.ok();
                server.shutdown();
            }
            Err(e) => {
                eprintln!("RPC 服务启动失败：{e}");
                runtime.shutdown().await;
                std::process::exit(1);
            }
        }
        return;
    }

    let Some(prompt) = cli.prompt else {
        eprintln!("无头模式需要 --prompt <文本>，或使用 --rpc <socket>");
        runtime.shutdown().await;
        std::process::exit(2);
    };

    let mut events = handle.subscribe_events();
    let reply = handle
        .send_command(AgentCommand::Prompt {
            text: prompt,
            images: Vec::new(),
            cwd: None,
        })
        .await;
    if !reply.ok {
        eprintln!(
            "命令被拒绝：{}",
            reply.error.map(|e| e.message).unwrap_or_default()
        );
        runtime.shutdown().await;
        std::process::exit(1);
    }

    let mut exit_code: i32 = 0;
    while let Ok(event) = events.recv().await {
        if cli.json_events {
            println!("{}", serde_json::to_string(&event).unwrap_or_default());
        } else {
            println!("{}", render_human(&event));
        }
        match event.payload {
            AgentEventPayload::Error { .. } => exit_code = 1,
            AgentEventPayload::AgentEnd { .. } => break,
            _ => {}
        }
    }

    runtime.shutdown().await;
    std::process::exit(exit_code);
}
