//! Agent page: session state, event reducer, input bar, panels and queue.
//!
//! The page owns only UI state. Every command the user can trigger is turned
//! into a [`UiAction`](crate::UiAction) the shell forwards to the runtime; the
//! kernel never reaches back into this module.

pub mod messages;
pub mod toolcard;
pub mod view;

use std::collections::{BTreeMap, HashMap};

use agent_protocol::{
    AgentEventPayload, AssistantDelta, BranchInfo, QueueKind, RegisteredToolInfo,
    SessionIndexEntry, SessionSnapshot, ThinkingLevel, UiMessage, UiPromptKind, UiPromptOption,
    UsageSummary,
};
use ui_core::editor::TextEditorState;
use ui_core::gesture::ScrollableState;
use ui_core::widgets::overlay::ToastState;

use crate::action::UiAction;
use crate::agent::messages::{CompactionRow, Row, SystemRow};
use crate::agent::toolcard::ToolCard;
use crate::agent::view::AgentHit;
use crate::render::HitRegion;
use ui_core::Point;

/// Model option offered by the model picker panel (host-fed from settings).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ModelOption {
    pub provider: String,
    pub model_id: String,
    pub label: String,
}

/// An attachment chip attached to the pending input.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct AttachmentChip {
    pub label: String,
    pub path: Option<String>,
}

/// Which queued destination the send button uses while a turn is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SendMode {
    /// `Steer`: interrupting message delivered before the next model request.
    #[default]
    Steer,
    /// `FollowUp`: queued task consumed when the agent would otherwise stop.
    FollowUp,
}

/// Open overlay panel on the Agent page.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OpenPanel {
    #[default]
    None,
    ModelPicker,
    ThinkingPicker,
    SessionDrawer,
    ToolPanel,
    TreePanel,
    Menu,
}

/// A prompt raised by an extension through `ui_request_input`.
#[derive(Clone, PartialEq, Debug)]
pub struct PromptView {
    pub prompt_id: String,
    pub kind: UiPromptKind,
    pub title: String,
    pub options: Vec<UiPromptOption>,
    pub timeout_ms: Option<u64>,
}

/// The Agent page reducer and interaction state.
#[derive(Clone, PartialEq, Debug)]
pub struct AgentPage {
    // Snapshot-derived session metadata.
    session_name: Option<String>,
    cwd: String,
    provider: String,
    model_id: String,
    thinking_level: ThinkingLevel,
    active_tools: Vec<String>,
    registered_tool_count: usize,
    run_state: RunStateKind,
    steering: Vec<String>,
    follow_up: Vec<String>,
    usage: UsageSummary,
    extension_statuses: BTreeMap<String, String>,

    // Message stream.
    rows: Vec<Row>,
    cards: HashMap<String, ToolCard>,

    // Input bar.
    input: TextEditorState,
    send_mode: SendMode,
    attachments: Vec<AttachmentChip>,

    // Overlays and transient UI state.
    panel: OpenPanel,
    prompt: Option<PromptView>,
    toasts: Vec<ToastState>,
    branches: Vec<BranchInfo>,
    session_list: Vec<SessionIndexEntry>,
    tool_list: Vec<RegisteredToolInfo>,
    model_options: Vec<ModelOption>,
    scroll: ScrollableState,
    streaming: bool,
    now_ms: u64,
    /// Hit regions registered during the last frame (cleared each draw).
    hits: Vec<HitRegion<AgentHit>>,
}

/// Mirror of the protocol `RunState`, kept local so the page layer has a
/// concrete, matchable copy.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RunStateKind {
    #[default]
    Idle,
    Streaming,
    ExecutingTools,
    Compacting,
}

impl From<agent_protocol::RunState> for RunStateKind {
    fn from(value: agent_protocol::RunState) -> Self {
        match value {
            agent_protocol::RunState::Idle => RunStateKind::Idle,
            agent_protocol::RunState::Streaming => RunStateKind::Streaming,
            agent_protocol::RunState::ExecutingTools => RunStateKind::ExecutingTools,
            agent_protocol::RunState::Compacting => RunStateKind::Compacting,
        }
    }
}

impl Default for AgentPage {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentPage {
    /// Construct an empty Agent page.
    pub fn new() -> Self {
        AgentPage {
            session_name: None,
            cwd: String::new(),
            provider: String::new(),
            model_id: String::new(),
            thinking_level: ThinkingLevel::Off,
            active_tools: Vec::new(),
            registered_tool_count: 0,
            run_state: RunStateKind::Idle,
            steering: Vec::new(),
            follow_up: Vec::new(),
            usage: UsageSummary::default(),
            extension_statuses: BTreeMap::new(),
            rows: Vec::new(),
            cards: HashMap::new(),
            input: TextEditorState::new(),
            send_mode: SendMode::Steer,
            attachments: Vec::new(),
            panel: OpenPanel::None,
            prompt: None,
            toasts: Vec::new(),
            branches: Vec::new(),
            session_list: Vec::new(),
            tool_list: Vec::new(),
            model_options: Vec::new(),
            scroll: ScrollableState::default(),
            streaming: false,
            now_ms: 0,
            hits: Vec::new(),
        }
    }

    /// Merge a full reconnect snapshot (design §7.2 / §7.5).
    pub fn apply_snapshot(&mut self, snapshot: SessionSnapshot) {
        self.session_name = snapshot.session_name;
        self.cwd = snapshot.cwd;
        self.provider = snapshot.provider;
        self.model_id = snapshot.model_id;
        self.thinking_level = snapshot.thinking_level;
        self.active_tools = snapshot.active_tool_names;
        self.registered_tool_count = snapshot.registered_tool_count;
        self.run_state = snapshot.run_state.into();
        self.steering = snapshot.steering_queue;
        self.follow_up = snapshot.follow_up_queue;
        self.usage = snapshot.usage;
        self.extension_statuses = snapshot.extension_statuses;
        self.branches = snapshot.branch_options;
        self.rows = snapshot
            .messages
            .into_iter()
            .map(Row::from_ui_message)
            .collect();
        self.cards = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::ToolCard(card) => Some((card.id.clone(), card.clone())),
                _ => None,
            })
            .collect();
        self.streaming = !matches!(self.run_state, RunStateKind::Idle);
    }

    /// Apply one kernel event payload. Returns actions for the shell.
    pub fn apply_payload(&mut self, payload: &AgentEventPayload) -> Vec<UiAction> {
        let mut actions = Vec::new();
        match payload {
            AgentEventPayload::AgentStart => {
                self.run_state = RunStateKind::Streaming;
                self.streaming = true;
            }
            AgentEventPayload::AgentEnd { new_messages } => {
                self.run_state = RunStateKind::Idle;
                self.streaming = false;
                for message in new_messages {
                    self.upsert_message(message.clone());
                }
            }
            AgentEventPayload::TurnStart { .. } | AgentEventPayload::TurnEnd { .. } => {}
            AgentEventPayload::MessageStart { message } => {
                self.upsert_message(message.clone());
            }
            AgentEventPayload::MessageEnd { message } => {
                self.upsert_message(message.clone());
                self.mark_row_done(&message_id(message));
            }
            AgentEventPayload::MessageUpdate {
                message,
                assistant_event,
            } => {
                self.apply_delta(message.clone(), assistant_event.clone());
            }
            AgentEventPayload::ToolExecutionStart {
                tool_call_id,
                tool_name,
                args,
            } => {
                self.tool_start(tool_call_id, tool_name, args.clone());
            }
            AgentEventPayload::ToolExecutionUpdate {
                tool_call_id,
                partial_result,
                ..
            } => {
                if let Some(card) = self.cards.get_mut(tool_call_id) {
                    card.push_partial(partial_result);
                }
            }
            AgentEventPayload::ToolExecutionEnd {
                tool_call_id,
                tool_name,
                result,
            } => {
                self.tool_finish(
                    tool_call_id,
                    tool_name,
                    result.text_of(),
                    result.details.as_ref().unwrap_or(&serde_json::Value::Null),
                    result.is_error,
                );
            }
            AgentEventPayload::CompactionStart { .. } => {
                self.run_state = RunStateKind::Compacting;
            }
            AgentEventPayload::CompactionEnd {
                summary,
                tokens_before,
                error,
                ..
            } => {
                self.run_state = RunStateKind::Idle;
                let id = format!("compaction-{}", self.now_ms);
                let text = error.clone().unwrap_or_else(|| {
                    summary
                        .clone()
                        .unwrap_or_else(|| "上下文已压缩".to_string())
                });
                self.rows.push(Row::Compaction(CompactionRow {
                    id,
                    summary: text,
                    tokens_before: *tokens_before,
                    expanded: false,
                    timestamp: self.now_ms as i64,
                }));
            }
            AgentEventPayload::QueueChanged {
                steering,
                follow_up,
            } => {
                self.steering = steering.clone();
                self.follow_up = follow_up.clone();
            }
            AgentEventPayload::ModelChanged { provider, model_id } => {
                self.provider = provider.clone();
                self.model_id = model_id.clone();
            }
            AgentEventPayload::ThinkingLevelChanged { level } => {
                self.thinking_level = *level;
            }
            AgentEventPayload::ActiveToolsChanged { active_tools } => {
                let added = active_tools
                    .iter()
                    .filter(|name| !self.active_tools.contains(name))
                    .cloned()
                    .collect::<Vec<_>>();
                self.active_tools = active_tools.clone();
                if !added.is_empty() {
                    let id = format!("tools-{}", self.now_ms);
                    self.rows.push(Row::SystemNotice(SystemRow {
                        id,
                        text: format!("已激活扩展工具：{}", added.join("、")),
                        timestamp: self.now_ms as i64,
                    }));
                }
            }
            AgentEventPayload::SessionChanged { name, .. } => {
                self.session_name = name.clone();
            }
            AgentEventPayload::TreeChanged { branches, .. } => {
                self.branches = branches.clone();
            }
            AgentEventPayload::ExtensionUiNotice { text, level, .. } => {
                let toast = ToastState::new(text.clone());
                self.toasts.push(toast);
                if matches!(level, agent_protocol::NoticeLevel::Error) {
                    self.rows.push(Row::SystemNotice(SystemRow {
                        id: format!("notice-{}", self.now_ms),
                        text: text.clone(),
                        timestamp: self.now_ms as i64,
                    }));
                }
            }
            AgentEventPayload::ExtensionStatusChanged {
                key,
                text,
                extension_name,
            } => {
                if text.is_empty() {
                    self.extension_statuses.remove(key);
                } else {
                    let label = if extension_name.is_empty() {
                        text.clone()
                    } else {
                        format!("{extension_name} · {text}")
                    };
                    self.extension_statuses.insert(key.clone(), label);
                }
            }
            AgentEventPayload::UiPromptRequest {
                prompt_id,
                kind,
                title,
                options,
                timeout_ms,
            } => {
                self.prompt = Some(PromptView {
                    prompt_id: prompt_id.clone(),
                    kind: *kind,
                    title: title.clone(),
                    options: options.clone(),
                    timeout_ms: *timeout_ms,
                });
            }
            AgentEventPayload::Error { message, .. } => {
                self.rows.push(Row::SystemNotice(SystemRow {
                    id: format!("error-{}", self.now_ms),
                    text: message.clone(),
                    timestamp: self.now_ms as i64,
                }));
                self.toasts.push(ToastState::new(message.clone()));
            }
        }
        actions.push(UiAction::Invalidate);
        actions
    }

    /// Upsert a message row from a protocol message.
    fn upsert_message(&mut self, message: UiMessage) {
        if let UiMessage::ToolResult {
            tool_call_id,
            tool_name,
            content,
            details,
            is_error,
            ..
        } = &message
        {
            let text: String = content
                .iter()
                .filter_map(|c| match c {
                    agent_protocol::ToolResultContent::Text { text } => Some(text.as_str()),
                    agent_protocol::ToolResultContent::Image { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.tool_finish(
                tool_call_id,
                tool_name,
                text,
                details.as_ref().unwrap_or(&serde_json::Value::Null),
                *is_error,
            );
            return;
        }
        let id = message_id(&message);
        let row = Row::from_ui_message(message);
        if let Some(existing) = self.rows.iter_mut().find(|r| r.id() == id) {
            *existing = row;
        } else {
            self.rows.push(row);
        }
    }

    /// Apply a streaming delta on top of the current partial message.
    fn apply_delta(&mut self, message: UiMessage, delta: Option<AssistantDelta>) {
        // Terminal `Done` event replaces the whole message from the kernel copy.
        if let Some(AssistantDelta::Done { message: done }) = &delta {
            let id = message_id(&message);
            let (content, stop_reason, error_message, usage, provider, model) = match done {
                agent_protocol::AgentMessage::Assistant {
                    content,
                    stop_reason,
                    error_message,
                    usage,
                    provider,
                    model,
                    ..
                } => (
                    content.clone(),
                    *stop_reason,
                    error_message.clone(),
                    *usage,
                    provider.clone(),
                    model.clone(),
                ),
                _ => (Vec::new(), None, None, None, None, None),
            };
            self.upsert_message(UiMessage::Assistant {
                id,
                content,
                stop_reason,
                error_message,
                usage,
                provider,
                model,
                timestamp: message_timestamp(&message),
            });
            return;
        }

        let id = message_id(&message);
        if !self.rows.iter().any(|r| r.id() == id) {
            let row = Row::from_ui_message(message);
            self.rows.push(row);
        }
        let Some(delta) = delta else { return };
        match delta {
            AssistantDelta::Start | AssistantDelta::TextStart | AssistantDelta::TextEnd => {}
            AssistantDelta::TextDelta { delta } => {
                if let Some(Row::Assistant(row)) = self.rows.iter_mut().find(|r| r.id() == id) {
                    row.push_text_delta(&delta);
                }
            }
            AssistantDelta::ThinkingStart | AssistantDelta::ThinkingEnd => {}
            AssistantDelta::ThinkingDelta { delta } => {
                if let Some(Row::Assistant(row)) = self.rows.iter_mut().find(|r| r.id() == id) {
                    row.push_thinking_delta(&delta);
                }
            }
            AssistantDelta::ToolCallStart { index, id, name } => {
                self.tool_start(&id, &name, serde_json::Value::Null);
                let _ = index;
            }
            AssistantDelta::ToolCallDelta { index, .. } => {
                let _ = index;
            }
            AssistantDelta::ToolCallEnd { index } => {
                let _ = index;
            }
            AssistantDelta::Error { message, .. } => {
                if let Some(Row::Assistant(row)) = self.rows.iter_mut().find(|r| r.id() == id) {
                    row.error = Some(message.clone());
                }
            }
            AssistantDelta::Done { .. } => {}
        }
    }

    fn mark_row_done(&mut self, id: &str) {
        if let Some(Row::Assistant(row)) = self.rows.iter_mut().find(|r| r.id() == id) {
            row.done = true;
        }
    }

    fn tool_start(&mut self, tool_call_id: &str, tool_name: &str, args: serde_json::Value) {
        let card = ToolCard::start(
            tool_call_id.to_string(),
            tool_name.to_string(),
            args,
            self.now_ms as i64,
        );
        self.cards.insert(tool_call_id.to_string(), card.clone());
        if !self.rows.iter().any(|r| r.id() == tool_call_id) {
            self.rows.push(Row::ToolCard(card));
        }
    }

    fn tool_finish(
        &mut self,
        tool_call_id: &str,
        tool_name: &str,
        result_text: String,
        details: &serde_json::Value,
        is_error: bool,
    ) {
        if let Some(card) = self.cards.get_mut(tool_call_id) {
            card.finish(result_text, details.clone(), is_error, self.now_ms as i64);
        } else {
            let mut card = ToolCard::start(
                tool_call_id.to_string(),
                tool_name.to_string(),
                details.clone(),
                self.now_ms as i64,
            );
            card.finish(result_text, details.clone(), is_error, self.now_ms as i64);
            self.cards.insert(tool_call_id.to_string(), card.clone());
        }
        if let Some(row) = self.rows.iter_mut().find(|r| r.id() == tool_call_id) {
            *row = Row::ToolCard(self.cards.get(tool_call_id).cloned().unwrap());
        } else {
            self.rows.push(Row::ToolCard(
                self.cards.get(tool_call_id).cloned().unwrap(),
            ));
        }
    }

    // ---- Host-fed reference lists -------------------------------------------------

    /// Replace the model picker options (host settings).
    pub fn set_model_options(&mut self, options: Vec<ModelOption>) {
        self.model_options = options;
    }

    /// Replace the historical session list (reply to `ListSessions`).
    pub fn set_session_list(&mut self, sessions: Vec<SessionIndexEntry>) {
        self.session_list = sessions;
    }

    /// Replace the registered tool list (reply to `ListRegisteredTools`).
    pub fn set_tool_list(&mut self, tools: Vec<RegisteredToolInfo>) {
        self.tool_list = tools;
    }

    // ---- Accessors used by the view ----------------------------------------------

    pub fn session_name(&self) -> Option<&str> {
        self.session_name.as_deref()
    }
    pub fn cwd(&self) -> &str {
        &self.cwd
    }
    pub fn provider(&self) -> &str {
        &self.provider
    }
    pub fn model_id(&self) -> &str {
        &self.model_id
    }
    pub fn thinking_level(&self) -> ThinkingLevel {
        self.thinking_level
    }
    pub fn active_tools(&self) -> &[String] {
        &self.active_tools
    }
    pub fn registered_tool_count(&self) -> usize {
        self.registered_tool_count
    }
    pub fn run_state(&self) -> RunStateKind {
        self.run_state
    }
    pub fn is_running(&self) -> bool {
        !matches!(self.run_state, RunStateKind::Idle)
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn cards(&self) -> &HashMap<String, ToolCard> {
        &self.cards
    }
    pub fn steering(&self) -> &[String] {
        &self.steering
    }
    pub fn follow_up(&self) -> &[String] {
        &self.follow_up
    }
    pub fn usage(&self) -> &UsageSummary {
        &self.usage
    }
    pub fn extension_statuses(&self) -> &BTreeMap<String, String> {
        &self.extension_statuses
    }
    pub fn input(&self) -> &TextEditorState {
        &self.input
    }
    pub fn input_mut(&mut self) -> &mut TextEditorState {
        &mut self.input
    }
    pub fn send_mode(&self) -> SendMode {
        self.send_mode
    }
    pub fn set_send_mode(&mut self, mode: SendMode) {
        self.send_mode = mode;
    }
    pub fn panel(&self) -> OpenPanel {
        self.panel
    }
    pub fn open_panel(&mut self, panel: OpenPanel) {
        self.panel = panel;
    }
    pub fn close_panel(&mut self) {
        self.panel = OpenPanel::None;
    }
    pub fn prompt(&self) -> Option<&PromptView> {
        self.prompt.as_ref()
    }
    pub fn toasts(&self) -> &[ToastState] {
        &self.toasts
    }
    pub fn branches(&self) -> &[BranchInfo] {
        &self.branches
    }
    pub fn session_list(&self) -> &[SessionIndexEntry] {
        &self.session_list
    }
    pub fn tool_list(&self) -> &[RegisteredToolInfo] {
        &self.tool_list
    }
    pub fn model_options(&self) -> &[ModelOption] {
        &self.model_options
    }
    pub fn attachments(&self) -> &[AttachmentChip] {
        &self.attachments
    }
    pub fn scroll(&self) -> &ScrollableState {
        &self.scroll
    }
    pub fn scroll_mut(&mut self) -> &mut ScrollableState {
        &mut self.scroll
    }

    /// Advance toast lifetimes and drop expired ones.
    pub fn advance_toasts(&mut self, dt_ms: u64) {
        let mut alive = Vec::new();
        for mut toast in self.toasts.drain(..) {
            if toast.advance(dt_ms) {
                alive.push(toast);
            }
        }
        self.toasts = alive;
    }

    /// Set the current clock (drives elapsed formatting and toast lifetimes).
    pub fn set_now_ms(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    // ---- Interaction actions ------------------------------------------------------

    /// Produce the send command for the current input, clearing the editor on
    /// success.
    pub fn send_input(&mut self) -> Option<UiAction> {
        let text = self.input.text().trim().to_string();
        if text.is_empty() {
            return None;
        }
        let images = self
            .attachments
            .iter()
            .filter_map(|chip| {
                chip.path
                    .as_ref()
                    .map(|path| agent_protocol::ImageAttachment {
                        data_base64: None,
                        path: Some(path.clone()),
                        mime_type: "application/octet-stream".to_string(),
                    })
            })
            .collect();
        let command = if self.is_running() {
            match self.send_mode {
                SendMode::Steer => agent_protocol::AgentCommand::Steer { text, images },
                SendMode::FollowUp => agent_protocol::AgentCommand::FollowUp { text },
            }
        } else {
            agent_protocol::AgentCommand::Prompt {
                text,
                images,
                cwd: None,
            }
        };
        self.input = TextEditorState::new();
        self.attachments.clear();
        Some(UiAction::SendCommand(command))
    }

    /// Abort the running turn.
    pub fn abort(&mut self) -> UiAction {
        UiAction::SendCommand(agent_protocol::AgentCommand::Abort)
    }

    /// Withdraw a queued message.
    pub fn remove_queued(&mut self, queue: QueueKind, index: usize) -> Option<UiAction> {
        let list = match queue {
            QueueKind::Steer => &mut self.steering,
            QueueKind::FollowUp => &mut self.follow_up,
        };
        if index >= list.len() {
            return None;
        }
        list.remove(index);
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::RemoveQueuedMessage {
                queue_kind: queue,
                index,
            },
        ))
    }

    /// Toggle a tool card's expanded state.
    pub fn toggle_card(&mut self, card_id: &str) {
        if let Some(card) = self.cards.get_mut(card_id) {
            card.toggle_expanded();
        }
    }

    /// Toggle a compaction summary row's expanded state.
    pub fn toggle_compaction(&mut self, row_id: &str) {
        if let Some(Row::Compaction(row)) = self.rows.iter_mut().find(|r| r.id() == row_id) {
            row.expanded = !row.expanded;
        }
    }

    /// Select a model from the picker list.
    pub fn select_model(&mut self, index: usize) -> Option<UiAction> {
        let option = self.model_options.get(index)?.clone();
        self.close_panel();
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::SetModel {
                provider: option.provider,
                model_id: option.model_id,
            },
        ))
    }

    /// Select a thinking level.
    pub fn select_thinking(&mut self, level: ThinkingLevel) -> Option<UiAction> {
        self.close_panel();
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::SetThinkingLevel { level },
        ))
    }

    /// Resume a historical session.
    pub fn resume_session(&mut self, index: usize) -> Option<UiAction> {
        let entry = self.session_list.get(index)?.clone();
        self.close_panel();
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::ResumeSession {
                session_file_path: entry.file_path,
            },
        ))
    }

    /// Navigate to a tree branch node.
    pub fn navigate_tree(&mut self, index: usize) -> Option<UiAction> {
        let branch = self.branches.get(index)?.clone();
        self.close_panel();
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::NavigateTree {
                target_id: branch.id,
                summarize: false,
            },
        ))
    }

    /// Toggle a registered tool in the active set.
    pub fn toggle_tool(&mut self, index: usize) -> Option<UiAction> {
        let tool = self.tool_list.get(index)?;
        let name = tool.declaration.name.clone();
        let active = if self.active_tools.contains(&name) {
            self.active_tools.retain(|n| n != &name);
            false
        } else {
            self.active_tools.push(name.clone());
            true
        };
        let _ = active;
        Some(UiAction::SendCommand(
            agent_protocol::AgentCommand::SetActiveTools {
                names: self.active_tools.clone(),
            },
        ))
    }

    /// New session command.
    pub fn new_session(&mut self) -> UiAction {
        UiAction::SendCommand(agent_protocol::AgentCommand::NewSession { cwd: None })
    }

    /// Compact command.
    pub fn compact(&mut self) -> UiAction {
        UiAction::SendCommand(agent_protocol::AgentCommand::Compact {
            custom_instructions: None,
        })
    }

    /// Retry / continue generation.
    pub fn retry_continue(&mut self) -> UiAction {
        UiAction::SendCommand(agent_protocol::AgentCommand::RetryContinue)
    }

    /// Reply to an extension prompt.
    pub fn respond_prompt(&mut self, option_index: Option<usize>) -> Option<UiAction> {
        let prompt = self.prompt.clone()?;
        let value = match option_index {
            Some(index) => prompt.options.get(index).map(|opt| opt.value.clone()),
            None => None,
        };
        self.prompt = None;
        Some(UiAction::RespondUiPrompt {
            prompt_id: prompt.prompt_id,
            value,
        })
    }

    /// Remove an input attachment chip.
    pub fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
        }
    }

    /// Current clock accessor for the view.
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Clear hit regions before a fresh frame.
    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Register a hit region for the current frame.
    pub fn add_hit(&mut self, rect: ui_core::geometry::Rect, target: AgentHit) {
        self.hits.push(HitRegion::new(rect, target));
    }

    /// Resolve a tap against the last frame's hit regions.
    pub fn hit(&self, point: Point) -> Option<&AgentHit> {
        crate::render::hit_at(&self.hits, point)
    }
}

fn message_id(message: &UiMessage) -> String {
    match message {
        UiMessage::User { id, .. }
        | UiMessage::Assistant { id, .. }
        | UiMessage::ToolResult { id, .. }
        | UiMessage::SystemNotice { id, .. }
        | UiMessage::CompactionDivider { id, .. }
        | UiMessage::Custom { id, .. } => id.clone(),
    }
}

fn message_timestamp(message: &UiMessage) -> i64 {
    match message {
        UiMessage::User { timestamp, .. }
        | UiMessage::Assistant { timestamp, .. }
        | UiMessage::ToolResult { timestamp, .. }
        | UiMessage::SystemNotice { timestamp, .. }
        | UiMessage::CompactionDivider { timestamp, .. }
        | UiMessage::Custom { timestamp, .. } => *timestamp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_protocol::{
        AgentEventPayload, AssistantContent, AssistantDelta, QueueKind, ToolResultPayload,
        UiPromptKind, UiPromptOption,
    };
    use serde_json::json;

    use super::messages::AssistantRow;

    fn assistant_message(id: &str) -> UiMessage {
        UiMessage::Assistant {
            id: id.to_string(),
            content: vec![AssistantContent::Text {
                text: String::new(),
            }],
            stop_reason: None,
            error_message: None,
            usage: None,
            provider: None,
            model: None,
            timestamp: 0,
        }
    }

    fn find_assistant<'a>(page: &'a AgentPage, id: &str) -> Option<&'a AssistantRow> {
        page.rows().iter().find_map(|r| match r {
            Row::Assistant(a) if a.id == id => Some(a),
            _ => None,
        })
    }

    #[test]
    fn streaming_text_and_thinking_deltas_accumulate() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::MessageStart {
            message: assistant_message("m1"),
        });
        page.apply_payload(&AgentEventPayload::MessageUpdate {
            message: assistant_message("m1"),
            assistant_event: Some(AssistantDelta::TextDelta {
                delta: "你好".to_string(),
            }),
        });
        page.apply_payload(&AgentEventPayload::MessageUpdate {
            message: assistant_message("m1"),
            assistant_event: Some(AssistantDelta::TextDelta {
                delta: "世界".to_string(),
            }),
        });
        page.apply_payload(&AgentEventPayload::MessageUpdate {
            message: assistant_message("m1"),
            assistant_event: Some(AssistantDelta::ThinkingDelta {
                delta: "先读一下文件".to_string(),
            }),
        });
        let row = find_assistant(&page, "m1").expect("assistant row exists");
        assert_eq!(row.text, "你好世界");
        assert_eq!(row.thinking, "先读一下文件");

        page.apply_payload(&AgentEventPayload::MessageEnd {
            message: assistant_message("m1"),
        });
        let row = find_assistant(&page, "m1").expect("assistant row is still present");
        assert!(row.done);
    }

    #[test]
    fn tool_card_runs_then_succeeds_then_fails() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::ToolExecutionStart {
            tool_call_id: "c1".to_string(),
            tool_name: "bash".to_string(),
            args: json!({"command": "ls -la"}),
        });
        page.apply_payload(&AgentEventPayload::ToolExecutionUpdate {
            tool_call_id: "c1".to_string(),
            tool_name: "bash".to_string(),
            partial_result: json!("running…"),
        });
        page.apply_payload(&AgentEventPayload::ToolExecutionEnd {
            tool_call_id: "c1".to_string(),
            tool_name: "bash".to_string(),
            result: ToolResultPayload::text("ok", Some(json!({"exit_code": 0}))),
        });
        let card = page.cards().get("c1").expect("card inserted");
        assert_eq!(card.status, toolcard::CardStatus::Success);
        assert!(!card.is_error);
        let summary = card.summary();
        assert!(summary.title.contains("ls -la"));
        assert_eq!(card.partial, "running…");

        page.apply_payload(&AgentEventPayload::ToolExecutionEnd {
            tool_call_id: "c1".to_string(),
            tool_name: "bash".to_string(),
            result: ToolResultPayload::error("boom", Some(json!({"exit_code": 1}))),
        });
        let card = page.cards().get("c1").expect("card still exists");
        assert_eq!(card.status, toolcard::CardStatus::Failed);
        assert!(card.is_error);
    }

    #[test]
    fn queue_changed_updates_both_queues() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::QueueChanged {
            steering: vec!["打断一下".to_string()],
            follow_up: vec!["稍后再做".to_string()],
        });
        assert_eq!(page.steering(), &["打断一下".to_string()]);
        assert_eq!(page.follow_up(), &["稍后再做".to_string()]);

        let action = page
            .remove_queued(QueueKind::Steer, 0)
            .expect("remove steer produces action");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::RemoveQueuedMessage { .. })
        ));
        assert!(page.steering().is_empty());
    }

    #[test]
    fn compaction_emits_divider_and_resets_idle() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::AgentStart);
        assert!(page.is_running());
        page.apply_payload(&AgentEventPayload::CompactionStart {
            reason: agent_protocol::CompactionReason::Manual,
        });
        page.apply_payload(&AgentEventPayload::CompactionEnd {
            summary: Some("已合并旧上下文".to_string()),
            tokens_before: Some(12000),
            tokens_after: None,
            error: None,
        });
        assert!(!page.is_running());
        let has_compaction = page
            .rows()
            .iter()
            .any(|r| matches!(r, Row::Compaction(c) if c.summary == "已合并旧上下文"));
        assert!(has_compaction, "compaction divider row present");
    }

    #[test]
    fn active_tools_changed_notifies_new_tools() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::ActiveToolsChanged {
            active_tools: vec!["browser".to_string()],
        });
        assert_eq!(page.active_tools(), &["browser".to_string()]);
        assert!(page
            .rows()
            .iter()
            .any(|r| matches!(r, Row::SystemNotice(n) if n.text.contains("browser"))));
    }

    #[test]
    fn extension_prompt_answers_and_clears() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::UiPromptRequest {
            prompt_id: "p1".to_string(),
            kind: UiPromptKind::Select,
            title: "选择一项".to_string(),
            options: vec![UiPromptOption {
                label: "选项 A".to_string(),
                value: json!("a"),
                description: None,
            }],
            timeout_ms: None,
        });
        assert!(page.prompt().is_some());
        let action = page
            .respond_prompt(Some(0))
            .expect("respond produces action");
        match action {
            UiAction::RespondUiPrompt { prompt_id, value } => {
                assert_eq!(prompt_id, "p1");
                assert_eq!(value, Some(json!("a")));
            }
            other => panic!("unexpected action {other:?}"),
        }
        assert!(page.prompt().is_none());
    }

    #[test]
    fn send_input_produces_prompt_or_steer_by_run_state() {
        let mut page = AgentPage::new();
        page.input_mut().set_text("先做这个".to_string(), 0);
        let action = page.send_input().expect("idle send produces command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::Prompt { .. })
        ));
        assert!(page.input().text().is_empty());

        page.apply_payload(&AgentEventPayload::AgentStart);
        page.input_mut().set_text("插一句".to_string(), 0);
        let action = page.send_input().expect("running send produces command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::Steer { .. })
        ));

        page.set_send_mode(SendMode::FollowUp);
        page.input_mut().set_text("排队任务".to_string(), 0);
        let action = page.send_input().expect("follow-up send produces command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::FollowUp { .. })
        ));
    }

    #[test]
    fn panel_commands_map_to_runtime_commands() {
        let mut page = AgentPage::new();

        page.set_model_options(vec![ModelOption {
            provider: "p".to_string(),
            model_id: "m2".to_string(),
            label: "模型二".to_string(),
        }]);
        let action = page.select_model(0).expect("model command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::SetModel { model_id, .. }) if model_id == "m2"
        ));

        page.set_session_list(vec![agent_protocol::SessionIndexEntry {
            session_id: "s9".to_string(),
            name: None,
            file_path: "sessions/s9.json".to_string(),
            cwd: "/".to_string(),
            created_at: 0,
            modified_at: 0,
            message_count: 0,
            preview: None,
        }]);
        let action = page.resume_session(0).expect("resume command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::ResumeSession { session_file_path })
                if session_file_path == "sessions/s9.json"
        ));

        page.set_tool_list(vec![agent_protocol::RegisteredToolInfo {
            declaration: agent_protocol::ToolDeclaration {
                name: "browser".to_string(),
                label: "Browser".to_string(),
                description: String::new(),
                prompt_snippet: None,
                prompt_guidelines: Vec::new(),
                parameters: serde_json::Value::Null,
                exposure: agent_protocol::ToolExposure::Core,
                default_active: false,
                execution_mode: agent_protocol::ExecutionMode::Parallel,
                source: None,
            },
            is_active: false,
        }]);
        let action = page.toggle_tool(0).expect("tool command");
        assert!(matches!(
            action,
            UiAction::SendCommand(agent_protocol::AgentCommand::SetActiveTools { names }) if names == ["browser"]
        ));

        assert!(matches!(
            page.compact(),
            UiAction::SendCommand(agent_protocol::AgentCommand::Compact { .. })
        ));
        assert!(matches!(
            page.retry_continue(),
            UiAction::SendCommand(agent_protocol::AgentCommand::RetryContinue)
        ));
    }

    #[test]
    fn unknown_tool_falls_back_to_generic() {
        let mut page = AgentPage::new();
        page.apply_payload(&AgentEventPayload::ToolExecutionStart {
            tool_call_id: "x1".to_string(),
            tool_name: "custom_extension".to_string(),
            args: json!({}),
        });
        page.apply_payload(&AgentEventPayload::ToolExecutionEnd {
            tool_call_id: "x1".to_string(),
            tool_name: "custom_extension".to_string(),
            result: ToolResultPayload::text("done", None),
        });
        let card = page.cards().get("x1").expect("generic card present");
        assert_eq!(card.summary().title, "custom_extension");
        // Cards start collapsed.
        assert!(!card.expanded);
        page.toggle_card("x1");
        let card = page.cards().get("x1").expect("card present");
        assert!(card.expanded);
    }
}
