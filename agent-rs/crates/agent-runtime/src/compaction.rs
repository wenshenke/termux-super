//! Context compaction: decide the split point, ask the current model for a
//! structured summary of the dropped region, and rebuild the in-memory context.

use std::sync::Arc;

use agent_core::convert::convert_to_llm;
use agent_core::model::{ModelClient, ModelError, ModelRequest, ModelResolver, ProviderApi};
use agent_protocol::{AgentMessage, AssistantDelta, ThinkingLevel};
use session_store::compaction::{estimate_context_tokens, plan_compaction};
use tokio_util::sync::CancellationToken;

/// Result of one compaction run.
#[derive(Debug, Clone)]
pub struct CompactionOutcome {
    /// Structured summary of the dropped history.
    pub summary: String,
    /// Estimated tokens before compaction (whole context).
    pub tokens_before: u64,
    /// Estimated tokens in the kept window after compaction.
    pub tokens_after: u64,
    /// Index (into the input slice) of the first verbatim message kept.
    pub keep_from_index: usize,
}

const SUMMARY_SYSTEM_PROMPT: &str = "你是一个对话历史压缩器。请把下面给出的、被截断的历史对话浓缩成结构化摘要，供后续模型接续工作。摘要必须包含：\n\
- 任务目标；\n\
- 已完成事项与关键结论；\n\
- 修改过或创建过的文件绝对路径清单；\n\
- 执行过的重要命令与结果；\n\
- 未完成待办；\n\
- 关键环境参数。\n\
只输出摘要正文，不要使用 Markdown 标题，不要复述对话原文。";

/// Estimate whether compaction is needed given the current context and the
/// model's window / configured threshold ratio.
pub fn needs_compaction(
    messages: &[AgentMessage],
    context_window: u32,
    threshold_ratio: f32,
) -> bool {
    if context_window == 0 {
        return false;
    }
    let tokens = estimate_context_tokens(messages);
    let ratio = tokens as f64 / context_window as f64;
    ratio >= (threshold_ratio as f64).clamp(0.05, 0.95)
}

/// Produce a summary for the dropped region and choose the split point.
///
/// The kept verbatim window is governed by `keep_recent_tokens`. The summary
/// call runs in a non-thinking, tool-free mode. On any model error the caller
/// keeps the original context (failure fallback).
#[allow(clippy::too_many_arguments)]
pub async fn summarize(
    client: &Arc<dyn ModelClient>,
    resolver: &Arc<dyn ModelResolver>,
    provider: &str,
    model_id: &str,
    messages: &[AgentMessage],
    keep_recent_tokens: u64,
    extra_instructions: Option<&str>,
    cancel: &CancellationToken,
) -> Result<CompactionOutcome, ModelError> {
    let plan = plan_compaction(messages, keep_recent_tokens);
    let tokens_before = plan.tokens_before;
    if plan.dropped_count == 0 || plan.keep_from_index >= messages.len() {
        return Ok(CompactionOutcome {
            summary: String::new(),
            tokens_before,
            tokens_after: plan.kept_tokens,
            keep_from_index: messages.len(),
        });
    }

    let resolved = resolver.resolve(provider, model_id).await?;
    let dropped: Vec<AgentMessage> = messages[..plan.keep_from_index].to_vec();

    let system = match extra_instructions {
        Some(extra) if !extra.trim().is_empty() => {
            format!("{SUMMARY_SYSTEM_PROMPT}\n\n用户补充的保留重点：{extra}")
        }
        _ => SUMMARY_SYSTEM_PROMPT.to_string(),
    };

    let history_role = convert_to_llm(&dropped, ProviderApi::OpenAiChat, false);
    let request = ModelRequest {
        model: resolved.clone(),
        system_prompt: Some(system),
        messages: history_role,
        tools: Vec::new(),
        max_tokens: Some(1024),
        thinking_level: ThinkingLevel::Off,
        cancel: cancel.clone(),
    };

    let mut receiver = client.stream(request).await?;
    let mut summary = String::new();
    while let Some(event) = receiver.recv().await {
        if cancel.is_cancelled() {
            break;
        }
        match event {
            AssistantDelta::TextDelta { delta } => summary.push_str(&delta),
            AssistantDelta::Done { .. } => break,
            AssistantDelta::Error { message, .. } => {
                return Err(ModelError::new(
                    agent_core::model::ModelErrorKind::Server,
                    message,
                ));
            }
            _ => {}
        }
    }

    let summary = summary.trim().to_string();
    Ok(CompactionOutcome {
        summary,
        tokens_before,
        tokens_after: plan.kept_tokens,
        keep_from_index: plan.keep_from_index,
    })
}
