//! HTTP transport: retry policy, stream driving and terminal message assembly.
//!
//! Retry scope (design §4.5 / §5.5):
//!
//! * connection establishment, 429 and 5xx responses are retried up to
//!   [`ProviderOptions::max_retries`] with capped exponential backoff plus
//!   ±20% jitter, honoring `Retry-After`; every backoff sleep is cancellable;
//! * once a 2xx response head arrives, there is no global total timeout —
//!   only an idle timeout for SSE bytes;
//! * a mid-stream failure before any content has appeared is still retryable;
//!   after content has been produced, the failure is surfaced as an
//!   non-retryable `Error` delta so the kernel can offer "continue".

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::header::{HeaderName, HeaderValue};
use tokio::sync::mpsc;

use agent_core::model::{
    ModelClient, ModelError, ModelErrorKind, ModelRequest, ModelStream, ProviderApi, ResolvedModel,
};
use agent_protocol::{AgentMessage, AssistantDelta, StopReason};

use super::adapters::{self, BuiltRequest};
use super::config::{ProviderOptions, ProviderRegistry};
use super::error::{backoff_delay, error_from_response, parse_retry_after};
use super::state::RunContent;
use crate::sse::SseParser;

const USER_AGENT: &str = "termux-agent/0.1";

impl ProviderRegistry {
    /// Lazily build (and cache) the shared reqwest client.
    pub(crate) fn http_client(&self) -> Result<&reqwest::Client, ModelError> {
        if self.client.get().is_none() {
            let built = build_client(&self.options)?;
            let _ = self.client.set(built);
        }
        Ok(self.client.get().expect("client just built"))
    }
}

#[async_trait]
impl ModelClient for ProviderRegistry {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let client = self.http_client()?.clone();
        let built = adapters::build_request(&request.model, &request)?;
        let headers = auth_headers(&request.model);
        let options = self.options.clone();
        let model = request.model.clone();
        let cancel = request.cancel.clone();

        let (tx, rx) = mpsc::channel::<AssistantDelta>(32);

        tokio::spawn(async move {
            let mut state = RunContent::new();
            let drive_result = drive_stream(
                &client, &options, &model, &built, &headers, &cancel, &mut state, &tx,
            )
            .await;

            match drive_result {
                Ok(()) => {}
                Err(err) => {
                    // After content exists, a partial message cannot be safely
                    // retried; downgrade the retryable flag accordingly.
                    let retryable = err.retryable && !state.content_started;
                    let _ = tx
                        .send(AssistantDelta::Error {
                            message: err.message,
                            retryable,
                        })
                        .await;
                    return;
                }
            }

            if cancel.is_cancelled() {
                let _ = tx
                    .send(AssistantDelta::Done {
                        message: aborted_message(&model),
                    })
                    .await;
                return;
            }

            state.close_thinking(&tx).await;
            state.close_text(&tx).await;
            let message = finalize_message(&model, state);
            let _ = tx.send(AssistantDelta::Done { message }).await;
        });

        Ok(rx)
    }
}

/// Connection + retry loop around one model request.
#[allow(clippy::too_many_arguments)]
async fn drive_stream(
    client: &reqwest::Client,
    options: &ProviderOptions,
    model: &ResolvedModel,
    built: &BuiltRequest,
    headers: &[(String, String)],
    cancel: &tokio_util::sync::CancellationToken,
    state: &mut RunContent,
    tx: &mpsc::Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    let mut attempt = 0u32;
    loop {
        if cancel.is_cancelled() {
            return Err(ModelError::cancelled());
        }

        let send_fut = build_request(client, &built.url, built, headers).send();
        let resp = match tokio::time::timeout(options.header_timeout, send_fut).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(e)) => {
                let err = classify_reqwest(&e);
                if err.retryable && attempt < options.max_retries {
                    backoff_sleep(attempt, options, None, cancel).await?;
                    attempt += 1;
                    continue;
                }
                return Err(err);
            }
            Err(_) => {
                let err = ModelError::new(
                    ModelErrorKind::Timeout,
                    "timed out waiting for response headers",
                );
                if err.retryable && attempt < options.max_retries {
                    backoff_sleep(attempt, options, None, cancel).await?;
                    attempt += 1;
                    continue;
                }
                return Err(err);
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let status_u16 = status.as_u16();
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok());
            let retry_after = parse_retry_after(retry_after);
            let body_bytes = resp.bytes().await.unwrap_or_default();
            let err = error_from_response(status_u16, &body_bytes);
            if err.retryable && attempt < options.max_retries {
                backoff_sleep(attempt, options, retry_after, cancel).await?;
                attempt += 1;
                continue;
            }
            return Err(err);
        }

        let _ = tx.send(AssistantDelta::Start).await;
        match consume_stream(resp, options, model.api, cancel, state, tx).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !state.content_started && e.retryable && attempt < options.max_retries {
                    attempt += 1;
                    continue;
                }
                return Err(e);
            }
        }
    }
}

/// Read the SSE body until EOF, `[DONE]`, cancellation or an error.
async fn consume_stream(
    resp: reqwest::Response,
    options: &ProviderOptions,
    api: ProviderApi,
    cancel: &tokio_util::sync::CancellationToken,
    state: &mut RunContent,
    tx: &mpsc::Sender<AssistantDelta>,
) -> Result<(), ModelError> {
    let mut byte_stream = resp.bytes_stream();
    let mut parser = SseParser::new();

    loop {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let next = tokio::time::timeout(options.idle_timeout, byte_stream.next()).await;
        match next {
            Err(_) => {
                return Err(ModelError::new(
                    ModelErrorKind::Timeout,
                    "stream idle timeout: no SSE bytes arrived within the idle window",
                )
                .with_retryable(true));
            }
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(classify_reqwest(&e)),
            Ok(Some(Ok(chunk))) => {
                for event in parser.push_bytes(&chunk) {
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    adapters::process_event(state, api, &event, tx).await?;
                }
                if parser.is_closed() {
                    break;
                }
            }
        }
    }

    for event in parser.finish() {
        adapters::process_event(state, api, &event, tx).await?;
    }
    Ok(())
}

fn build_request<'a>(
    client: &'a reqwest::Client,
    url: &str,
    built: &'a BuiltRequest,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    let mut request = client.post(url).json(&built.body);
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            request = request.header(name, value);
        }
    }
    request
}

fn auth_headers(model: &ResolvedModel) -> Vec<(String, String)> {
    let mut headers = model.headers.clone();
    match model.api {
        ProviderApi::Anthropic => {
            headers.push(("x-api-key".to_string(), model.api_key.clone()));
            headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        }
        _ => {
            if !model.api_key.is_empty() {
                headers.push((
                    "Authorization".to_string(),
                    format!("Bearer {}", model.api_key),
                ));
            }
        }
    }
    headers
}

fn classify_reqwest(e: &reqwest::Error) -> ModelError {
    let kind = if e.is_timeout() {
        ModelErrorKind::Timeout
    } else {
        ModelErrorKind::Network
    };
    ModelError::new(kind, e.to_string())
}

async fn backoff_sleep(
    attempt: u32,
    options: &ProviderOptions,
    retry_after: Option<Duration>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), ModelError> {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let delay = backoff_delay(
        attempt,
        options.backoff_base,
        options.backoff_max,
        retry_after,
        seed,
    );
    tokio::select! {
        _ = cancel.cancelled() => Err(ModelError::cancelled()),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

/// Build the shared reqwest client: rustls roots, optional extra CA file,
/// optional proxy, connect timeout; no global total timeout.
pub(crate) fn build_client(options: &ProviderOptions) -> Result<reqwest::Client, ModelError> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(options.connect_timeout)
        .user_agent(USER_AGENT);

    if let Some(proxy) = &options.proxy {
        let proxy = reqwest::Proxy::all(proxy)
            .map_err(|e| ModelError::config(format!("invalid proxy `{proxy}`: {e}")))?;
        builder = builder.proxy(proxy);
    }

    if let Some(ca_path) = &options.tls_extra_ca_file {
        if ca_path.exists() {
            let pem = std::fs::read(ca_path)
                .map_err(|e| ModelError::config(format!("read CA file {ca_path:?}: {e}")))?;
            for block in split_pem(&pem) {
                let cert = reqwest::Certificate::from_pem(&block)
                    .map_err(|e| ModelError::config(format!("parse extra CA: {e}")))?;
                builder = builder.add_root_certificate(cert);
            }
        }
    }

    builder
        .build()
        .map_err(|e| ModelError::config(format!("build HTTP client: {e}")))
}

/// Split a concatenated PEM file into individual certificate blocks.
fn split_pem(pem: &[u8]) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(pem);
    let mut blocks = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        current.push_str(line);
        current.push('\n');
        if line.contains("-----END CERTIFICATE-----") {
            blocks.push(current.into_bytes());
            current = String::new();
        }
    }
    if !current.trim().is_empty() {
        blocks.push(current.into_bytes());
    }
    blocks
}

fn finalize_message(model: &ResolvedModel, state: RunContent) -> AgentMessage {
    let has_usage = state.usage.input_tokens > 0 || state.usage.output_tokens > 0;
    let usage = has_usage.then_some(state.usage);
    let stop_reason = state.stop_reason;
    let content = state.finalize_blocks();
    AgentMessage::Assistant {
        content,
        api: Some(model.api.as_str().to_string()),
        provider: Some(model.provider.clone()),
        model: Some(model.model_id.clone()),
        usage,
        stop_reason: Some(stop_reason),
        error_message: None,
        timestamp: agent_protocol::now_ms(),
    }
}

fn aborted_message(model: &ResolvedModel) -> AgentMessage {
    AgentMessage::Assistant {
        content: Vec::new(),
        api: Some(model.api.as_str().to_string()),
        provider: Some(model.provider.clone()),
        model: Some(model.model_id.clone()),
        usage: None,
        stop_reason: Some(StopReason::Aborted),
        error_message: None,
        timestamp: agent_protocol::now_ms(),
    }
}
