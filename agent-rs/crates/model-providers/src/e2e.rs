//! Offline end-to-end tests against a loopback TCP listener. No real network.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use agent_core::model::{ModelClient, ModelRequest, ModelStream, ProviderApi, ResolvedModel};
use agent_protocol::{AssistantDelta, LlmMessage};

use crate::config::{ModelDefinition, ProviderDefinition, ProviderOptions, ProviderRegistry};
use crate::testutil::test_model;

/// Loopback handler: given the raw request body, returns (status, response body).
type RequestHandler = Arc<dyn Fn(&[u8]) -> (u16, String) + Send + Sync>;

const SUCCESS_SSE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"闭环成功，无真实网络。\"}}]}\n\n",
    "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n"
);

struct LoopbackServer {
    addr: String,
    _task: tokio::task::JoinHandle<()>,
}

fn short_options() -> ProviderOptions {
    ProviderOptions {
        connect_timeout: Duration::from_secs(5),
        header_timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_secs(5),
        max_retries: 3,
        backoff_base: Duration::from_millis(200),
        backoff_max: Duration::from_millis(500),
        ..Default::default()
    }
}

async fn spawn_server(handler: RequestHandler) -> LoopbackServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _addr)) = listener.accept().await else {
                return;
            };
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut byte = [0u8];
                loop {
                    if socket.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    buf.push(byte[0]);
                    if buf.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let headers = String::from_utf8_lossy(&buf);
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|s| s.trim().parse::<usize>().unwrap_or(0))
                    })
                    .unwrap_or(0);
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    socket.read_exact(&mut body).await.unwrap();
                }
                let (status, body_text) = handler(&body);
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_text.len(),
                    body_text
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    LoopbackServer { addr, _task: task }
}

fn registry_for(base_url: &str) -> ProviderRegistry {
    let providers = vec![ProviderDefinition {
        name: "loopback".to_string(),
        api: ProviderApi::OpenAiChat,
        base_url: Some(base_url.to_string()),
        headers: Vec::new(),
        models: vec![ModelDefinition {
            id: "test-model".to_string(),
            display_name: None,
            context_window: 32000,
            max_tokens: 4096,
            supports_images: true,
            supports_reasoning: true,
        }],
    }];
    let mut credentials = std::collections::BTreeMap::new();
    insert_secret(&mut credentials);
    ProviderRegistry::new(providers, credentials, short_options())
}

fn insert_secret(credentials: &mut std::collections::BTreeMap<String, String>) {
    credentials.insert("loopback".to_string(), "loopback-secret".to_string());
}

fn request_for(base_url: &str) -> ModelRequest {
    let mut model: ResolvedModel = test_model(ProviderApi::OpenAiChat);
    model.base_url = base_url.to_string();
    ModelRequest {
        model,
        system_prompt: Some("system".to_string()),
        messages: vec![LlmMessage::user_text("你好")],
        tools: vec![],
        max_tokens: None,
        thinking_level: agent_protocol::ThinkingLevel::Off,
        cancel: Default::default(),
    }
}

async fn collect(mut rx: ModelStream) -> Vec<AssistantDelta> {
    let mut out = Vec::new();
    while let Some(delta) = rx.recv().await {
        out.push(delta);
    }
    out
}

#[tokio::test]
async fn e2e_chat_stream_success_over_loopback() {
    let server = spawn_server(Arc::new(|_body: &[u8]| (200, SUCCESS_SSE.to_string()))).await;
    let registry = registry_for(&server.addr);
    let request = request_for(&server.addr);

    let stream = registry.stream(request).await.expect("stream starts");
    let deltas = collect(stream).await;

    let last = deltas.last().expect("terminal delta");
    match last {
        AssistantDelta::Done { message } => {
            let text = message.plain_text();
            assert_eq!(text, "闭环成功，无真实网络。");
        }
        other => panic!("expected Done, got {other:?}"),
    }
}

#[tokio::test]
async fn e2e_retries_after_429_then_succeeds() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let server = spawn_server(Arc::new(move |_body: &[u8]| {
        let n = handler_calls.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            (429, String::new())
        } else {
            (200, SUCCESS_SSE.to_string())
        }
    }))
    .await;

    let registry = registry_for(&server.addr);
    let request = request_for(&server.addr);
    let stream = registry.stream(request).await.expect("stream starts");
    let deltas = collect(stream).await;

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let last = deltas.last().expect("terminal delta");
    assert!(matches!(last, AssistantDelta::Done { .. }));
}
