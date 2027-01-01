//! Append-only JSONL session tree (design 4.8), context reconstruction,
//! UI message view and session listing.

pub mod entry;

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde_json::Value;

use agent_protocol::{AgentMessage, SessionIndexEntry, ThinkingLevel, UiMessage};

use crate::error::{StoreError, StoreResult};
use crate::paths::resolve_session_path;

pub use entry::{new_entry_id, Entry, EntryBody, SessionHeader};

/// Marker describing the nearest compaction on the current branch.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionMarker {
    /// Compaction entry id.
    pub entry_id: String,
    /// Summarized history text.
    pub summary: String,
    /// Token count before compaction.
    pub tokens_before: u64,
}

/// Rebuilt model-facing context for a leaf node.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextView {
    /// Messages to send to the model: optional synthesized summary message
    /// first, then the kept recent messages.
    pub messages: Vec<AgentMessage>,
    /// Nearest compaction on the branch, if any.
    pub compaction: Option<CompactionMarker>,
    /// Ids of every entry on the root → leaf chain, oldest first.
    pub leaf_chain_ids: Vec<String>,
}

/// State metadata recovered from the latest state-change entries on a branch.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionState {
    /// Current provider (latest `model_change`).
    pub provider: Option<String>,
    /// Current model id (latest `model_change`).
    pub model_id: Option<String>,
    /// Current thinking level.
    pub thinking_level: ThinkingLevel,
    /// Currently active tool names.
    pub active_tools: Vec<String>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            provider: None,
            model_id: None,
            thinking_level: ThinkingLevel::Off,
            active_tools: Vec::new(),
        }
    }
}

/// An open session tree file. All writes are append-only: the file is never
/// rewritten wholesale (design 4.8).
pub struct SessionFile {
    path: std::path::PathBuf,
    header: SessionHeader,
    entries: Vec<Entry>,
    leaf_id: String,
    index: HashMap<String, usize>,
}

impl SessionFile {
    /// Create a brand-new session file at `path`, writing the header line.
    pub fn create_new(path: &Path, cwd: String, session_id: String) -> StoreResult<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
            }
        }
        let header = SessionHeader::new(session_id, cwd);
        let file = Self {
            path: path.to_path_buf(),
            header: header.clone(),
            entries: Vec::new(),
            leaf_id: String::new(),
            index: HashMap::new(),
        };
        file.append_value(&header.to_value())?;
        Ok(file)
    }

    /// Open an existing session file. A trailing half-written corrupt line is
    /// tolerated (U15): loading stops at the last valid entry.
    pub fn open(path: &Path) -> StoreResult<Self> {
        let text = fs::read_to_string(path).map_err(|e| StoreError::io(path, e))?;
        Self::from_text(path, &text)
    }

    /// Open an existing file, or create one if it does not exist.
    pub fn open_or_create(path: &Path, cwd: &str) -> StoreResult<Self> {
        if path.exists() {
            Self::open(path)
        } else {
            let session_id = new_entry_id();
            Self::create_new(path, cwd.to_string(), session_id)
        }
    }

    /// Shared loader used by [`Self::open`] and [`list_sessions`].
    fn from_text(path: &Path, text: &str) -> StoreResult<Self> {
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        let header_value: Value = serde_json::from_str(first).map_err(|e| StoreError::Json {
            path: path.to_path_buf(),
            line: 1,
            source: e,
        })?;
        let header = SessionHeader::from_value(&header_value).ok_or_else(|| {
            StoreError::tree(format!("{}: missing session header", path.display()))
        })?;

        let mut entries: Vec<Entry> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();

        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            let value = match serde_json::from_str::<Value>(line) {
                Ok(v) => v,
                // Corrupt trailing half-line (U15): stop at the last valid entry.
                Err(_) => break,
            };
            match Entry::from_value(&value) {
                Some(entry) => {
                    index.insert(entry.id.clone(), entries.len());
                    entries.push(entry);
                }
                // Unknown future entry type: ignore without failing.
                None => continue,
            }
        }

        let leaf_id = entries.last().map(|e| e.id.clone()).unwrap_or_default();
        Ok(Self {
            path: path.to_path_buf(),
            header,
            entries,
            leaf_id,
            index,
        })
    }

    // ---- read access -----------------------------------------------------

    /// File path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Session header.
    pub fn header(&self) -> &SessionHeader {
        &self.header
    }

    /// Session id.
    pub fn session_id(&self) -> &str {
        &self.header.session_id
    }

    /// Initial working directory.
    pub fn cwd(&self) -> &str {
        &self.header.cwd
    }

    /// Current leaf node id (empty if the session has no entries yet).
    pub fn leaf_id(&self) -> &str {
        &self.leaf_id
    }

    /// All entries in file order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Alias for [`Self::entries`]: every persisted entry in file order.
    pub fn read_entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Look up an entry by id.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.index.get(id).map(|&i| &self.entries[i])
    }

    /// Reconstruct the root → `leaf_id` chain, oldest first.
    pub fn chain_from(&self, leaf_id: &str) -> StoreResult<Vec<Entry>> {
        let mut chain: Vec<Entry> = Vec::new();
        let mut current = if leaf_id.is_empty() {
            None
        } else {
            Some(leaf_id.to_string())
        };
        let mut visited = std::collections::HashSet::new();
        while let Some(id) = current {
            if !visited.insert(id.clone()) {
                return Err(StoreError::tree("cycle detected in session tree"));
            }
            let entry = self
                .entry(&id)
                .ok_or_else(|| StoreError::tree(format!("unknown node id {id}")))?;
            current = entry.parent_id.clone();
            chain.push(entry.clone());
        }
        chain.reverse();
        Ok(chain)
    }

    // ---- append operations ----------------------------------------------

    fn append_entry(&mut self, body: EntryBody) -> StoreResult<Entry> {
        let entry = Entry::new(body, Some(self.leaf_id.clone()).filter(|p| !p.is_empty()));
        self.index.insert(entry.id.clone(), self.entries.len());
        self.entries.push(entry.clone());
        self.leaf_id = entry.id.clone();
        self.append_value(&entry.to_value())?;
        Ok(entry)
    }

    /// Append a persisted agent message.
    pub fn append_message(&mut self, message: AgentMessage) -> StoreResult<Entry> {
        self.append_entry(EntryBody::Message { message })
    }

    /// Append a provider/model change marker.
    pub fn append_model_change(&mut self, provider: String, model: String) -> StoreResult<Entry> {
        self.append_entry(EntryBody::ModelChange { provider, model })
    }

    /// Append a thinking-level change marker.
    pub fn append_thinking_level_change(&mut self, level: ThinkingLevel) -> StoreResult<Entry> {
        self.append_entry(EntryBody::ThinkingLevelChange { level })
    }

    /// Append an active-tools change marker.
    pub fn append_active_tools_change(&mut self, active_tools: Vec<String>) -> StoreResult<Entry> {
        self.append_entry(EntryBody::ActiveToolsChange { active_tools })
    }

    /// Append a non-destructive compaction entry (see [`crate::compaction`]).
    pub fn append_compaction(
        &mut self,
        summary: String,
        first_kept_entry_id: String,
        tokens_before: u64,
    ) -> StoreResult<Entry> {
        let body = crate::compaction::create_compaction_entry_body(
            summary,
            first_kept_entry_id,
            tokens_before,
        );
        self.append_entry(body)
    }

    /// Append a branch summary saved when leaving a branch.
    pub fn append_branch_summary(
        &mut self,
        summary: String,
        from_id: String,
    ) -> StoreResult<Entry> {
        self.append_entry(EntryBody::BranchSummary { summary, from_id })
    }

    /// Attach a bookmark label to a node.
    pub fn add_label(&mut self, target_id: String, label: String) -> StoreResult<Entry> {
        self.append_entry(EntryBody::Label { target_id, label })
    }

    /// Append extension-private persisted state.
    pub fn append_custom(&mut self, custom_type: String, data: Value) -> StoreResult<Entry> {
        self.append_entry(EntryBody::Custom { custom_type, data })
    }

    /// Append an extension-produced visible message.
    pub fn append_custom_message(
        &mut self,
        custom_type: String,
        content: Option<String>,
        display: bool,
        details: Option<Value>,
    ) -> StoreResult<Entry> {
        self.append_entry(EntryBody::CustomMessage {
            custom_type,
            content,
            display,
            details,
        })
    }

    /// Update the session display name (latest `session_info` wins).
    pub fn set_session_name(&mut self, name: Option<String>) -> StoreResult<Entry> {
        self.append_entry(EntryBody::SessionInfo { name, pinned: None })
    }

    /// Update the pinned flag (latest `session_info` wins).
    pub fn set_pinned(&mut self, pinned: bool) -> StoreResult<Entry> {
        self.append_entry(EntryBody::SessionInfo {
            name: None,
            pinned: Some(pinned),
        })
    }

    // ---- tree operations -------------------------------------------------

    /// Set the current leaf pointer in memory (no write). The previous branch
    /// stays fully intact on disk.
    pub fn set_leaf(&mut self, target_id: &str) -> StoreResult<()> {
        if self.entry(target_id).is_none() {
            return Err(StoreError::tree(format!("unknown node id {target_id}")));
        }
        self.leaf_id = target_id.to_string();
        Ok(())
    }

    /// Navigate the tree to an existing node (design `NavigateTree`): only the
    /// leaf pointer moves; the original branch is preserved.
    pub fn navigate_tree(&mut self, target_id: &str) -> StoreResult<()> {
        self.set_leaf(target_id)
    }

    /// Fork: copy the root → `from_id` chain into a new session file. The
    /// original session and file are untouched. The new file's leaf is
    /// `from_id`; entry ids are preserved for traceability.
    pub fn fork_to_file(&self, from_id: &str, new_path: &Path) -> StoreResult<SessionFile> {
        let chain = self.chain_from(from_id)?;
        if chain.is_empty() {
            return Err(StoreError::tree("cannot fork an empty session"));
        }
        let new_header = SessionHeader::new(new_entry_id(), self.header.cwd.clone());
        if let Some(parent) = new_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
            }
        }
        let mut index = HashMap::new();
        for (i, entry) in chain.iter().enumerate() {
            index.insert(entry.id.clone(), i);
        }
        let fork = Self {
            path: new_path.to_path_buf(),
            header: new_header,
            entries: chain.clone(),
            leaf_id: from_id.to_string(),
            index,
        };
        fork.append_value(&fork.header.to_value())?;
        for entry in &chain {
            fork.append_value(&entry.to_value())?;
        }
        Ok(fork)
    }

    /// Current display name (latest `session_info` on the chain wins).
    pub fn session_name(&self) -> Option<String> {
        self.entries.iter().rev().find_map(|e| match &e.body {
            EntryBody::SessionInfo { name: Some(n), .. } => Some(n.clone()),
            _ => None,
        })
    }

    /// All labels, grouped by target node id.
    pub fn labels(&self) -> BTreeMap<String, Vec<String>> {
        let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for entry in &self.entries {
            if let EntryBody::Label { target_id, label } = &entry.body {
                map.entry(target_id.clone())
                    .or_default()
                    .push(label.clone());
            }
        }
        map
    }

    /// Direct children of a node (entries whose `parentId` points at it).
    pub fn branch_children(&self, id: &str) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|e| e.parent_id.as_deref() == Some(id))
            .collect()
    }

    // ---- reconstruction --------------------------------------------------

    /// Rebuild the model-facing context at `leaf_id`.
    ///
    /// # Compaction summary representation
    /// When the nearest compaction on the branch is reached, the summarized
    /// ancestors are dropped and a single synthesized message is injected:
    /// [`AgentMessage::System`] with content `"[上下文压缩摘要]\n\n<summary>"`
    /// and empty tool declaration lists. This keeps the summary out of the
    /// user/assistant transcript while remaining visible to the LLM
    /// conversion layer.
    pub fn build_context(&self, leaf_id: &str) -> StoreResult<ContextView> {
        let chain = self.chain_from(leaf_id)?;
        let leaf_chain_ids: Vec<String> = chain.iter().map(|e| e.id.clone()).collect();

        let compaction_idx = chain
            .iter()
            .rposition(|e| matches!(e.body, EntryBody::Compaction { .. }));

        // Resolve the kept anchor: the nearest compaction's `firstKeptEntryId`
        // pins the first verbatim message on this chain. Ancestors before that
        // anchor are folded into the summary; entries at or after it are kept.
        let mut kept_start = 0;
        let mut compaction: Option<CompactionMarker> = None;
        let mut summary_text: Option<String> = None;
        let mut compaction_timestamp = 0;

        if let Some(idx) = compaction_idx {
            let EntryBody::Compaction {
                summary,
                first_kept_entry_id,
                tokens_before,
            } = &chain[idx].body
            else {
                unreachable!()
            };
            compaction = Some(CompactionMarker {
                entry_id: chain[idx].id.clone(),
                summary: summary.clone(),
                tokens_before: *tokens_before,
            });
            summary_text = Some(summary.clone());
            compaction_timestamp = chain[idx].timestamp;
            kept_start = chain
                .iter()
                .position(|e| e.id == *first_kept_entry_id)
                .unwrap_or(idx.saturating_sub(1));
        }

        // Tool pairing invariant (U14): the kept window must not split a
        // toolCall / toolResult pair. Pull an orphaned kept result's call back
        // into the window if it exists earlier on the chain.
        let mut kept_calls: HashMap<String, usize> = HashMap::new();
        for (i, entry) in chain.iter().enumerate().skip(kept_start) {
            let EntryBody::Message { message } = &entry.body else {
                continue;
            };
            let AgentMessage::Assistant { .. } = message else {
                continue;
            };
            for call in message.tool_calls() {
                kept_calls.insert(call.id.to_string(), i);
            }
        }

        for entry in chain.iter().skip(kept_start) {
            let EntryBody::Message { message } = &entry.body else {
                continue;
            };
            let AgentMessage::ToolResult { tool_call_id, .. } = message else {
                continue;
            };
            if !kept_calls.contains_key(tool_call_id) {
                if let Some(call_pos) = chain.iter().position(|e| {
                    let EntryBody::Message { message: m } = &e.body else {
                        return false;
                    };
                    let AgentMessage::Assistant { .. } = m else {
                        return false;
                    };
                    m.tool_calls().iter().any(|c| c.id == tool_call_id)
                }) {
                    kept_start = kept_start.min(call_pos);
                }
            }
        }

        // Build messages from the final kept range.
        let mut messages: Vec<AgentMessage> = Vec::new();
        if let Some(summary) = summary_text {
            messages.push(AgentMessage::System {
                content: format!("[上下文压缩摘要]\n\n{summary}"),
                tools_added: Vec::new(),
                tools_removed: Vec::new(),
                timestamp: compaction_timestamp,
            });
        }

        let mut kept_call_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for entry in chain.iter().skip(kept_start) {
            match &entry.body {
                EntryBody::Message { message } => {
                    if let AgentMessage::Assistant { .. } = message {
                        for call in message.tool_calls() {
                            kept_call_ids.insert(call.id.to_string());
                        }
                    }
                    messages.push(message.clone());
                }
                EntryBody::CustomMessage {
                    custom_type,
                    content,
                    display,
                    details,
                } => {
                    messages.push(AgentMessage::Custom {
                        custom_type: custom_type.clone(),
                        content: content.clone(),
                        display: *display,
                        details: details.clone(),
                        timestamp: entry.timestamp,
                    });
                }
                _ => continue,
            }
        }

        // Drop any toolResult whose call exists nowhere on the chain (crash
        // recovery artifact), so every kept result has a matching call.
        messages.retain(|m| match m {
            AgentMessage::ToolResult { tool_call_id, .. } => kept_call_ids.contains(tool_call_id),
            _ => true,
        });

        Ok(ContextView {
            messages,
            compaction,
            leaf_chain_ids,
        })
    }

    /// Recover state metadata at `leaf_id`: latest model / thinking level /
    /// active tools on the chain.
    pub fn state_at(&self, leaf_id: &str) -> StoreResult<SessionState> {
        let chain = self.chain_from(leaf_id)?;
        let mut state = SessionState::default();
        for entry in &chain {
            match &entry.body {
                EntryBody::ModelChange { provider, model } => {
                    state.provider = Some(provider.clone());
                    state.model_id = Some(model.clone());
                }
                EntryBody::ThinkingLevelChange { level } => {
                    state.thinking_level = *level;
                }
                EntryBody::ActiveToolsChange { active_tools } => {
                    state.active_tools = active_tools.clone();
                }
                _ => continue,
            }
        }
        Ok(state)
    }

    /// Build the UI-visible message stream for the current branch (design 7.5):
    /// full visible message flow with compaction dividers and system notices.
    pub fn build_ui_messages(&self, leaf_id: &str) -> StoreResult<Vec<UiMessage>> {
        let chain = self.chain_from(leaf_id)?;
        let mut out = Vec::new();
        for entry in &chain {
            match &entry.body {
                EntryBody::Message { message } => match message {
                    AgentMessage::User { content, timestamp } => {
                        out.push(UiMessage::User {
                            id: entry.id.clone(),
                            content: content.clone(),
                            timestamp: *timestamp,
                        });
                    }
                    AgentMessage::Assistant {
                        content,
                        stop_reason,
                        error_message,
                        usage,
                        provider,
                        model,
                        timestamp,
                        ..
                    } => {
                        out.push(UiMessage::Assistant {
                            id: entry.id.clone(),
                            content: content.clone(),
                            stop_reason: *stop_reason,
                            error_message: error_message.clone(),
                            usage: *usage,
                            provider: provider.clone(),
                            model: model.clone(),
                            timestamp: *timestamp,
                        });
                    }
                    AgentMessage::ToolResult {
                        tool_call_id,
                        tool_name,
                        content,
                        details,
                        is_error,
                        timestamp,
                    } => {
                        out.push(UiMessage::ToolResult {
                            id: entry.id.clone(),
                            tool_call_id: tool_call_id.clone(),
                            tool_name: tool_name.clone(),
                            content: content.clone(),
                            details: details.clone(),
                            is_error: *is_error,
                            timestamp: *timestamp,
                        });
                    }
                    AgentMessage::Custom {
                        custom_type,
                        content,
                        details,
                        timestamp,
                        ..
                    } => {
                        out.push(UiMessage::Custom {
                            id: entry.id.clone(),
                            custom_type: custom_type.clone(),
                            content: content.clone(),
                            details: details.clone(),
                            timestamp: *timestamp,
                        });
                    }
                    // Runtime-only system declarations are not UI messages.
                    AgentMessage::System { .. } => continue,
                },
                EntryBody::CustomMessage {
                    custom_type,
                    content,
                    display,
                    details,
                } => {
                    if *display {
                        out.push(UiMessage::Custom {
                            id: entry.id.clone(),
                            custom_type: custom_type.clone(),
                            content: content.clone(),
                            details: details.clone(),
                            timestamp: entry.timestamp,
                        });
                    }
                }
                EntryBody::Compaction {
                    summary,
                    tokens_before,
                    ..
                } => {
                    out.push(UiMessage::CompactionDivider {
                        id: entry.id.clone(),
                        summary: summary.clone(),
                        tokens_before: Some(*tokens_before),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::BranchSummary { summary, .. } => {
                    out.push(UiMessage::SystemNotice {
                        id: entry.id.clone(),
                        text: format!("分支摘要：{summary}"),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::Label { label, .. } => {
                    out.push(UiMessage::SystemNotice {
                        id: entry.id.clone(),
                        text: format!("书签「{label}」"),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::ModelChange { provider, model } => {
                    out.push(UiMessage::SystemNotice {
                        id: entry.id.clone(),
                        text: format!("模型切换：{provider}/{model}"),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::ThinkingLevelChange { level } => {
                    out.push(UiMessage::SystemNotice {
                        id: entry.id.clone(),
                        text: format!("思考等级：{}", level.as_str()),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::ActiveToolsChange { active_tools } => {
                    out.push(UiMessage::SystemNotice {
                        id: entry.id.clone(),
                        text: format!("激活工具：{}", active_tools.join(", ")),
                        timestamp: entry.timestamp,
                    });
                }
                EntryBody::Custom { .. } | EntryBody::SessionInfo { .. } => continue,
            }
        }
        Ok(out)
    }

    // ---- low-level write -------------------------------------------------

    fn append_value(&self, value: &Value) -> StoreResult<()> {
        let line = serde_json::to_string(value)
            .map_err(|e| StoreError::config(format!("serialize session line: {e}")))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| StoreError::io(&self.path, e))?;
        writeln!(file, "{line}").map_err(|e| StoreError::io(&self.path, e))?;
        let _ = file.flush();
        let _ = file.sync_all();
        Ok(())
    }
}

/// Scan `sessions_dir` for session JSONL files and build index entries.
///
/// Files are grouped by encoded cwd; see [`crate::paths::encode_dir_name`].
/// Corrupt files are skipped rather than aborting the listing.
pub fn list_sessions(
    sessions_dir: &Path,
    limit: usize,
    offset: usize,
) -> (Vec<SessionIndexEntry>, usize) {
    let mut entries: Vec<SessionIndexEntry> = Vec::new();

    for dir_entry in walkdir::WalkDir::new(sessions_dir)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = dir_entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        let Ok(file) = SessionFile::from_text(path, &text) else {
            continue;
        };
        let message_count = file
            .entries()
            .iter()
            .filter(|e| {
                matches!(
                    e.body,
                    EntryBody::Message { .. } | EntryBody::CustomMessage { .. }
                )
            })
            .count();
        let preview = file.entries().iter().find_map(|e| match &e.body {
            EntryBody::Message {
                message: AgentMessage::User { .. },
            } => Some(truncate(&message_plain(e), 80)),
            _ => None,
        });
        let modified_at = fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(file.header.created_at);
        entries.push(SessionIndexEntry {
            session_id: file.session_id().to_string(),
            name: file.session_name(),
            file_path: path.to_string_lossy().to_string(),
            cwd: file.cwd().to_string(),
            created_at: file.header.created_at,
            modified_at,
            message_count,
            preview,
        });
    }

    entries.sort_by_key(|e| std::cmp::Reverse(e.modified_at));
    let total = entries.len();
    let paginated = entries.into_iter().skip(offset).take(limit).collect();
    (paginated, total)
}

fn message_plain(entry: &Entry) -> String {
    match &entry.body {
        EntryBody::Message { message } => message.plain_text(),
        EntryBody::CustomMessage { content, .. } => content.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

fn truncate(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Convenience: resolve the standard session file path for a session under
/// `sessions_dir` (encoded cwd + timestamped file name).
pub fn default_session_path(
    sessions_dir: &Path,
    cwd: &str,
    session_id: &str,
    created_at: i64,
) -> std::path::PathBuf {
    resolve_session_path(sessions_dir, cwd, session_id, created_at)
}
