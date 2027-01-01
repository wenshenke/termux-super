//! Tool execution cards: state machine, per-tool styling registry and the
//! progressive-disclosure rules (design §7.6, §6.3).
//!
//! A card starts in [`CardStatus::Running`] when the kernel emits
//! `ToolExecutionStart`, streams its partial result through
//! [`ToolCard::push_partial`], and settles to success / failure on
//! `ToolExecutionEnd`. Cards are collapsed by default and expand on tap; long
//! output is truncated to the collapsed line count until the card opens.

use serde_json::Value;

use crate::details::{bool_field, diff_rows, str_field, string_array, u64_field, DiffRow};

/// Lifecycle state of one tool execution card.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardStatus {
    /// Tool call registered, result not yet received.
    Running,
    /// Result returned without error.
    Success,
    /// Result returned with `is_error = true`.
    Failed,
}

/// Which self-drawn card layout the registry selects for a tool name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardStyle {
    Bash,
    Read,
    Edit,
    Write,
    ToolSearch,
    Browser,
    Terminal,
    Files,
    Generic,
}

/// Registry: map a tool name to its card style.
pub fn style_for(tool_name: &str) -> CardStyle {
    match tool_name {
        "bash" => CardStyle::Bash,
        "read" => CardStyle::Read,
        "edit" => CardStyle::Edit,
        "write" => CardStyle::Write,
        "tool_search" => CardStyle::ToolSearch,
        "browser" => CardStyle::Browser,
        "terminal" => CardStyle::Terminal,
        "files" | "fm_show" | "files_ui" => CardStyle::Files,
        _ => CardStyle::Generic,
    }
}

/// Rendered summary fields extracted from arguments + details, so the view
/// layer never re-parses the JSON.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct CardSummary {
    /// Primary one-line subject (command, file path, activated tools, …).
    pub title: String,
    /// Secondary meta line (exit code, elapsed, line range, screenshot…).
    pub meta: String,
    /// Body lines visible while collapsed (tail of the output).
    pub body: String,
    /// Diff rows for edit cards.
    pub diff: Vec<DiffRow>,
    /// Tools matched / activated by a `tool_search` card.
    pub tools: Vec<String>,
    /// Screenshot / preview local path, if any.
    pub preview_path: Option<String>,
    /// Output was truncated by the tool; a full-log hint may be shown.
    pub truncated: bool,
    /// Full-output log path when the tool persisted the complete output.
    pub full_output_path: Option<String>,
}

/// State of a tool execution card in the message stream.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolCard {
    /// Kernel tool-call id (`toolCallId`).
    pub id: String,
    /// Kernel tool name.
    pub name: String,
    /// Raw arguments JSON text as streamed by the model.
    pub args: String,
    /// Parsed arguments object (empty object until parse succeeds).
    pub args_value: Value,
    pub status: CardStatus,
    /// Elapsed time in milliseconds at settle time.
    pub elapsed_ms: u64,
    /// Partial streamed output accumulated so far.
    pub partial: String,
    /// Result text fed back to the model, after settle.
    pub result_text: String,
    /// Structured UI details from the tool result / start payload.
    pub details: Value,
    /// Whether the result was an error.
    pub is_error: bool,
    /// Whether the card body is expanded.
    pub expanded: bool,
    /// Timestamp (ms) when the card started; drives elapsed formatting.
    pub started_at: i64,
}

impl ToolCard {
    /// Create a running card from a `ToolExecutionStart` payload.
    pub fn start(id: String, name: String, args: Value, now_ms: i64) -> Self {
        let args_text = match &args {
            Value::Object(_) | Value::Array(_) => args.to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let args_value = if args_text.is_empty() {
            Value::Object(serde_json::Map::new())
        } else {
            args
        };
        ToolCard {
            id,
            name,
            args: args_text,
            args_value,
            status: CardStatus::Running,
            elapsed_ms: 0,
            partial: String::new(),
            result_text: String::new(),
            details: Value::Null,
            is_error: false,
            expanded: false,
            started_at: now_ms,
        }
    }

    /// Append a streamed `tool_execution_update` partial result.
    pub fn push_partial(&mut self, partial: &Value) {
        let text = match partial {
            Value::String(s) => s.clone(),
            other => crate::details::json_preview(other),
        };
        if !text.is_empty() {
            if !self.partial.is_empty() && !self.partial.ends_with('\n') {
                self.partial.push('\n');
            }
            self.partial.push_str(&text);
        }
    }

    /// Settle the card on `ToolExecutionEnd`.
    pub fn finish(&mut self, result_text: String, details: Value, is_error: bool, now_ms: i64) {
        self.status = if is_error {
            CardStatus::Failed
        } else {
            CardStatus::Success
        };
        self.is_error = is_error;
        self.result_text = result_text;
        self.details = details;
        self.elapsed_ms = (now_ms - self.started_at).max(0) as u64;
    }

    /// Expanded-state toggle.
    pub fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    /// Extract the view-level summary from arguments + details.
    pub fn summary(&self) -> CardSummary {
        let style = style_for(&self.name);
        let args = &self.args_value;
        let details = &self.details;
        let mut summary = CardSummary::default();

        match style {
            CardStyle::Bash => {
                summary.title = str_field(args, "command").unwrap_or_else(|| self.name.clone());
                let exit =
                    u64_field(details, "exit_code").or_else(|| u64_field(details, "exitCode"));
                let elapsed = u64_field(details, "wall_time_seconds")
                    .map(|s| format!("{s}s"))
                    .unwrap_or_else(|| format_elapsed(self.elapsed_ms));
                let mut meta_parts = Vec::new();
                if let Some(code) = exit {
                    meta_parts.push(format!("exit {code}"));
                }
                meta_parts.push(elapsed);
                summary.meta = meta_parts.join(" · ");
                summary.body = if self.result_text.is_empty() {
                    self.partial.clone()
                } else {
                    self.result_text.clone()
                };
                summary.truncated = bool_field(details, "truncated");
                summary.full_output_path = str_field(details, "full_output_path")
                    .or_else(|| str_field(details, "fullOutputPath"));
            }
            CardStyle::Read => {
                let path = str_field(args, "path").unwrap_or_default();
                summary.title = crate::details::shorten_path(&path, 48);
                let offset = u64_field(args, "offset");
                let limit = u64_field(args, "limit");
                let mut meta = String::new();
                if let (Some(offset), Some(limit)) = (offset, limit) {
                    meta = format!("行 {offset}–{}", offset + limit.saturating_sub(1));
                }
                let kind = str_field(details, "kind")
                    .or_else(|| str_field(details, "mime_type"))
                    .unwrap_or_default();
                if !kind.is_empty() {
                    meta = if meta.is_empty() {
                        kind
                    } else {
                        format!("{meta} · {kind}")
                    };
                }
                summary.meta = meta;
                summary.preview_path =
                    str_field(details, "path").or_else(|| str_field(details, "thumbnail_path"));
                summary.body = self.result_text.clone();
            }
            CardStyle::Edit => {
                let path = str_field(args, "path").unwrap_or_default();
                summary.title = crate::details::shorten_path(&path, 48);
                summary.meta = format!("{} 行变更", diff_rows(details).len());
                summary.diff = diff_rows(details);
            }
            CardStyle::Write => {
                let path = str_field(args, "path").unwrap_or_default();
                summary.title = crate::details::shorten_path(&path, 48);
                let bytes = u64_field(details, "bytes").or_else(|| u64_field(details, "size"));
                let created = bool_field(details, "created");
                let mut meta = Vec::new();
                if let Some(bytes) = bytes {
                    meta.push(format!("{bytes} 字节"));
                }
                meta.push(if created { "新建" } else { "覆盖" }.to_string());
                summary.meta = meta.join(" · ");
                summary.body = str_field(args, "content").unwrap_or_default();
            }
            CardStyle::ToolSearch => {
                let query = str_field(args, "query").unwrap_or_default();
                summary.title = if query.is_empty() {
                    "tool_search".to_string()
                } else {
                    format!("搜索 “{query}”")
                };
                let mut tools = string_array(details, "activated");
                if tools.is_empty() {
                    tools = string_array(details, "matched");
                }
                if tools.is_empty() {
                    tools = string_array(args, "names");
                }
                summary.tools = tools;
            }
            CardStyle::Browser => {
                summary.title = str_field(details, "title")
                    .or_else(|| str_field(details, "url"))
                    .unwrap_or_else(|| "browser".to_string());
                let url = str_field(details, "url");
                let action = str_field(details, "action").or_else(|| str_field(details, "summary"));
                summary.meta = [url, action]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                summary.preview_path = str_field(details, "screenshot_path")
                    .or_else(|| str_field(details, "thumbnail_path"));
                let steps = u64_field(details, "steps");
                if let Some(steps) = steps {
                    summary.meta = if summary.meta.is_empty() {
                        format!("{steps} 步操作")
                    } else {
                        format!("{} · {steps} 步操作", summary.meta)
                    };
                }
            }
            CardStyle::Terminal => {
                summary.title = str_field(details, "session")
                    .or_else(|| str_field(args, "session"))
                    .unwrap_or_else(|| "terminal".to_string());
                summary.meta = str_field(details, "action")
                    .or_else(|| str_field(details, "summary"))
                    .unwrap_or_default();
            }
            CardStyle::Files => {
                summary.title = str_field(details, "path")
                    .or_else(|| str_field(args, "path"))
                    .unwrap_or_else(|| "files".to_string());
                summary.meta = str_field(details, "summary").unwrap_or_default();
            }
            CardStyle::Generic => {
                summary.title = self.name.clone();
                let detail = crate::details::json_preview(details);
                summary.meta = detail;
                summary.body = if self.result_text.is_empty() {
                    self.partial.clone()
                } else {
                    self.result_text.clone()
                };
            }
        }
        summary
    }
}

/// Format an elapsed millisecond duration as a short meta label.
pub fn format_elapsed(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        let secs = ms as f32 / 1000.0;
        if secs < 10.0 {
            format!("{secs:.1}s")
        } else {
            format!("{secs:.0}s")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registry_covers_core_and_extension_tools() {
        assert_eq!(style_for("bash"), CardStyle::Bash);
        assert_eq!(style_for("read"), CardStyle::Read);
        assert_eq!(style_for("edit"), CardStyle::Edit);
        assert_eq!(style_for("write"), CardStyle::Write);
        assert_eq!(style_for("tool_search"), CardStyle::ToolSearch);
        assert_eq!(style_for("browser"), CardStyle::Browser);
        assert_eq!(style_for("terminal"), CardStyle::Terminal);
        assert_eq!(style_for("files"), CardStyle::Files);
        assert_eq!(style_for("fm_show"), CardStyle::Files);
        assert_eq!(style_for("files_ui"), CardStyle::Files);
        assert_eq!(style_for("some_future_tool"), CardStyle::Generic);
    }

    #[test]
    fn edit_card_extracts_diff_rows() {
        let mut card = ToolCard::start(
            "e1".to_string(),
            "edit".to_string(),
            json!({"path": "src/main.rs"}),
            0,
        );
        card.finish(
            String::new(),
            json!({"hunks": [
                {"op": "add", "text": "const a = 1;"},
                {"op": "del", "text": "const b = 2;"},
            ]}),
            false,
            10,
        );
        let summary = card.summary();
        assert!(summary.title.contains("main.rs"));
        assert_eq!(summary.diff.len(), 2);
        assert_eq!(summary.diff[0].prefix, '+');
        assert_eq!(summary.diff[1].prefix, '-');
    }

    #[test]
    fn bash_card_records_truncation_and_full_log() {
        let mut card = ToolCard::start(
            "b1".to_string(),
            "bash".to_string(),
            json!({"command": "cat x"}),
            0,
        );
        card.finish(
            "tail output".to_string(),
            json!({"exit_code": 0, "truncated": true, "full_output_path": "run.log"}),
            false,
            20,
        );
        let summary = card.summary();
        assert!(summary.truncated);
        assert_eq!(summary.full_output_path, Some("run.log".to_string()));
        assert!(summary.meta.contains("exit 0"));
    }

    #[test]
    fn tool_search_collects_activated_tools() {
        let mut card = ToolCard::start(
            "s1".to_string(),
            "tool_search".to_string(),
            json!({"query": "文件"}),
            0,
        );
        card.finish(
            String::new(),
            json!({"activated": ["files", "browser"]}),
            false,
            5,
        );
        let summary = card.summary();
        assert!(summary.title.contains("文件"));
        assert_eq!(
            summary.tools,
            vec!["files".to_string(), "browser".to_string()]
        );
    }

    #[test]
    fn card_lifecycle_moves_running_to_success() {
        let mut card = ToolCard::start(
            "l1".to_string(),
            "read".to_string(),
            json!({"path": "a.md"}),
            0,
        );
        assert_eq!(card.status, CardStatus::Running);
        assert!(!card.expanded);
        card.finish("body".to_string(), json!({}), false, 30);
        assert_eq!(card.status, CardStatus::Success);
        assert!(!card.is_error);
        card.finish("boom".to_string(), json!({}), true, 40);
        assert_eq!(card.status, CardStatus::Failed);
        assert!(card.is_error);
    }
}
