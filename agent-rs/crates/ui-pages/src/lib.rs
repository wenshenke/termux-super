//! # ui-pages
//!
//! The four-screen self-drawn page layer for the Termux Agent shell.
//!
//! This crate consumes the stable [`ui-core`](ui_core) rendering primitives and
//! the [`agent-protocol`](agent_protocol) DTOs, and exposes a single entry
//! point ([`UiApp`) to the shell / runtime assembly. It owns **no** kernel
//! loop, model provider, extension implementation, Android View or JNI code.
//!
//! ## Pages
//!
//! | Page id | Surface | Owner in this crate |
//! |---|---|---|
//! | [`PAGE_AGENT`] (1) | Conversation: timeline, tool cards, queue, input bar, panels | [`agent::AgentPage`] |
//! | [`PAGE_TERMINAL_NATIVE`] (2) | Native terminal (host-embedded, no self-drawn surface) | — |
//! | [`PAGE_FILES`] (3) | Dual-pane file manager | [`files::FilesPage`] |
//! | [`PAGE_BROWSER_PANEL`] (4) | Tab overview, address draft, bookmarks | [`browser::BrowserPanelPage`] |
//! | [`PAGE_BROWSER_FULLSCREEN_TOP`] (40) | Fullscreen browser top bar | [`browser::BrowserBarPage`] |
//! | [`PAGE_BROWSER_FULLSCREEN_BOTTOM`] (41) | Fullscreen browser bottom bar | [`browser::BrowserBarPage`] |
//! | [`PAGE_TERMINAL_CHROME`] (50) | Terminal tab strip + extra keys | [`terminal::TerminalChromePage`] |
//!
//! ## Data flow
//!
//! * [`UiApp::set_snapshot`] replaces the whole UI state from a reconnect
//!   snapshot; [`UiApp::apply_event`] folds one kernel event on top, with
//!   `seq` deduplication.
//! * Every user interaction resolves to a [`UiAction`] that the shell forwards
//!   to the runtime / bridge. The page layer never calls the kernel directly.

mod action;
mod agent;
mod browser;
mod details;
mod files;
mod page_ids;
mod render;
mod terminal;

pub use action::{
    BrowserChromeAction, ConflictDecision, EditorSearchAction, FilesOp, HapticKind, TaskOp,
    ToolchainOp, TransferOp, TrashOp, UiAction,
};
pub use agent::{
    AgentPage, AttachmentChip, ModelOption, OpenPanel, PromptView, ProviderApi, SendMode,
    SettingsSummary, SetupField, SkillListItem,
};
pub use browser::{BarHit, BrowserBarPage, BrowserHit, BrowserPanelPage, BrowserTabView};
pub use details::format_bytes;
pub use files::{
    ApkInfo, AppEntry, ArchiveEntry, ArchiveFeed, CaseRule, ChannelInfo, ChannelKind, ChannelProbe,
    ConflictInfo, EditorFeed, FileEntry, FileKind, FilesHit, FilesOverlay, FilesOverlayHit,
    FilesOverlayKind, FilesPage, HexFeed, JadxFeed, JadxFile, JadxNode, Pane, PreviewInfo,
    QuickLink, RenameField, RenamePreview, RenameRule, RenameState, TaskStatus, TaskView,
    ToolchainTool, TrashEntry,
};
pub use page_ids::{
    page_label, PAGE_AGENT, PAGE_BROWSER_FULLSCREEN_BOTTOM, PAGE_BROWSER_FULLSCREEN_TOP,
    PAGE_BROWSER_PANEL, PAGE_FILES, PAGE_TERMINAL_CHROME, PAGE_TERMINAL_NATIVE, SELF_DRAWN_PAGES,
};
pub use render::{make_rect, Ctx, HitRegion, RenderResult};
pub use terminal::{TerminalChromePage, TerminalHit, TerminalSessionView};

use agent::view::AgentHit;
use agent_protocol::{AgentEvent, SessionSnapshot};
use browser::view as browser_view;
use files::view as files_view;
use terminal::view as terminal_view;
use ui_core::{
    Canvas, FontStore, Icon, Point, Rect, Size, TextEditorState, Theme, ThemeMode, UiPrefs,
    WrapMode,
};

/// Fullscreen browser top bar height (dp).
pub const BROWSER_TOP_BAR_H: f32 = 46.0;
/// Fullscreen browser bottom bar height (dp).
pub const BROWSER_BOTTOM_BAR_H: f32 = 44.0;

/// Page-layer facade constructed once per host surface.
///
/// The shell owns the Android `View` and the frame buffer; this object holds
/// pure UI state, themes, the shared font store and one reusable raster canvas.
pub struct UiApp {
    theme: Theme,
    prefs: UiPrefs,
    fonts: FontStore,
    canvas: Canvas,

    agent: AgentPage,
    terminal: TerminalChromePage,
    files: FilesPage,
    browser_panel: BrowserPanelPage,
    browser_top: BrowserBarPage,
    browser_bottom: BrowserBarPage,

    last_applied_seq: u64,
    switcher_open: bool,
    last_size: Size,
    last_panel: OpenPanel,
    last_setup_required: bool,
    theme_dirty: bool,
}

impl UiApp {
    /// Construct a new page app.
    ///
    /// * `prefs` — persisted appearance / behavior preferences.
    /// * `system_is_dark` — current system dark-mode preference (used when the
    ///   prefs theme mode is `system`).
    pub fn new(prefs: UiPrefs, system_is_dark: bool) -> Self {
        let theme = Theme::derive(prefs.theme_mode, system_is_dark, &prefs);
        let canvas = Canvas::new(1, 1).expect("1x1 canvas always allocates");
        UiApp {
            theme,
            prefs,
            fonts: FontStore::new(),
            canvas,
            agent: AgentPage::new(),
            terminal: TerminalChromePage::new(true),
            files: FilesPage::default(),
            browser_panel: BrowserPanelPage::default(),
            browser_top: BrowserBarPage::default(),
            browser_bottom: BrowserBarPage::default(),
            last_applied_seq: 0,
            switcher_open: false,
            last_size: Size::new(1.0, 1.0),
            last_panel: OpenPanel::None,
            last_setup_required: false,
            theme_dirty: false,
        }
    }

    /// Re-resolve the theme after preferences or system dark mode changed.
    pub fn apply_prefs(&mut self, prefs: UiPrefs, system_is_dark: bool) {
        self.theme = Theme::derive(prefs.theme_mode, system_is_dark, &prefs);
        self.prefs = prefs;
    }

    /// Mutable access to the shared font store so the host can register
    /// platform font files (monospace / CJK / emoji fallbacks) before drawing.
    pub fn fonts_mut(&mut self) -> &mut FontStore {
        &mut self.fonts
    }

    /// Whether at least one face has been registered with the font store.
    pub fn has_fonts(&self) -> bool {
        self.fonts.has_fonts()
    }

    /// Replace all UI state from a reconnect snapshot (design §7.2 / §7.5).
    pub fn set_snapshot(&mut self, snapshot: SessionSnapshot) {
        self.last_applied_seq = snapshot.last_event_seq;
        self.agent.apply_snapshot(snapshot);
    }

    /// Fold one kernel event into the UI state.
    ///
    /// Events with `seq <= last_applied_seq` are dropped as duplicates / stale
    /// replay. Returns actions the shell must forward (commands, haptics,
    /// navigation).
    pub fn apply_event(&mut self, event: AgentEvent) -> Vec<UiAction> {
        if event.seq <= self.last_applied_seq {
            return Vec::new();
        }
        self.last_applied_seq = event.seq;
        self.agent.set_now_ms(event.timestamp.max(0) as u64);
        self.agent.apply_payload(&event.payload)
    }

    /// Render one page surface.
    ///
    /// * `width_px` / `height_px` — surface size in **physical pixels** (the
    ///   host bitmap dimensions).
    /// * `density` — physical pixels per dp; logical layout is performed in dp
    ///   with `logical = physical / density`, and every geometric / text
    ///   quantity is scaled back to physical pixels at rasterization.
    /// * `time_ms` — current clock in milliseconds.
    ///
    /// The returned [`RenderResult`] exposes the RGBA8 premultiplied frame
    /// buffer at physical-pixel resolution; its `size` and `native_rects` are
    /// in dp.
    pub fn render_page(
        &mut self,
        page_id: i32,
        width_px: u32,
        height_px: u32,
        density: f32,
        time_ms: u64,
    ) -> RenderResult<'_> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        let density = density.max(1.0);
        if self.canvas.width() != width_px || self.canvas.height() != height_px {
            let _ = self.canvas.resize(width_px, height_px);
        }
        let dp_w = width_px as f32 / density;
        let dp_h = height_px as f32 / density;
        self.last_size = Size::new(dp_w, dp_h);
        self.agent.set_now_ms(time_ms);
        self.agent.advance_toasts(16);

        let bounds = make_rect(0.0, 0.0, dp_w, dp_h);
        let mut actions = Vec::new();
        let mut native_rects = Vec::new();

        {
            let mut ctx = Ctx {
                canvas: &mut self.canvas,
                theme: &self.theme,
                prefs: &self.prefs,
                fonts: &mut self.fonts,
                bounds,
                now_ms: time_ms,
                scale: density,
            };
            match page_id {
                PAGE_AGENT => agent::view::draw_page(&mut self.agent, &mut ctx, &mut actions),
                PAGE_TERMINAL_CHROME => {
                    terminal_view::draw_page(&mut self.terminal, &mut ctx, &mut native_rects);
                }
                PAGE_FILES => files_view::draw_page(&mut self.files, &mut ctx),
                PAGE_BROWSER_PANEL => browser_view::draw_panel(&mut self.browser_panel, &mut ctx),
                PAGE_BROWSER_FULLSCREEN_TOP => {
                    browser_view::draw_top_bar(&mut self.browser_top, &mut ctx)
                }
                PAGE_BROWSER_FULLSCREEN_BOTTOM => {
                    browser_view::draw_bottom_bar(&mut self.browser_bottom, &mut ctx)
                }
                _ => {
                    ctx.fill(bounds, self.theme.colors.bg);
                }
            }
            if self.switcher_open && page_id == PAGE_AGENT {
                draw_switcher(&mut self.agent, &mut ctx, &mut actions);
            }
        }

        if matches!(
            page_id,
            PAGE_BROWSER_FULLSCREEN_TOP | PAGE_BROWSER_FULLSCREEN_BOTTOM
        ) {
            native_rects.push(self.browser_webview_rect(dp_w, dp_h));
        }

        let panel_changed = self.agent.panel() != self.last_panel;
        self.last_panel = self.agent.panel();
        let setup_changed = self.agent.setup_required() != self.last_setup_required;
        self.last_setup_required = self.agent.setup_required();
        let theme_dirty = self.theme_dirty;
        self.theme_dirty = false;
        let needs_redraw = self.agent.is_running()
            || !self.agent.toasts().is_empty()
            || self.switcher_open
            || panel_changed
            || setup_changed
            || theme_dirty;
        RenderResult {
            canvas: &self.canvas,
            page_id,
            size: self.last_size,
            actions,
            native_rects,
            needs_redraw,
        }
    }

    /// Resolve a tap at `point` (dp) on the given page. Returns the actions
    /// produced by the hit target.
    pub fn tap(&mut self, page_id: i32, point: Point) -> Vec<UiAction> {
        match page_id {
            PAGE_AGENT => {
                let hit = self.agent.hit(point).cloned();
                hit.map(|hit| self.dispatch_agent_hit(&hit))
                    .unwrap_or_default()
            }
            PAGE_TERMINAL_CHROME => {
                let hit = self.terminal.hit(point).cloned();
                hit.map(|hit| self.dispatch_terminal_hit(&hit))
                    .unwrap_or_default()
            }
            PAGE_FILES => {
                if let Some(hit) = self.files.overlay_hit(point).cloned() {
                    self.dispatch_files_overlay_hit(&hit)
                } else {
                    let hit = self.files.hit(point).cloned();
                    hit.map(|hit| self.dispatch_files_hit(&hit))
                        .unwrap_or_default()
                }
            }
            PAGE_BROWSER_PANEL => {
                let hit = self.browser_panel.hit(point).cloned();
                hit.map(|hit| self.dispatch_browser_hit(&hit))
                    .unwrap_or_default()
            }
            PAGE_BROWSER_FULLSCREEN_TOP => {
                let hit = self.browser_top.hit(point).cloned();
                hit.map(|hit| self.dispatch_bar_hit(&hit))
                    .unwrap_or_default()
            }
            PAGE_BROWSER_FULLSCREEN_BOTTOM => {
                let hit = self.browser_bottom.hit(point).cloned();
                hit.map(|hit| self.dispatch_bar_hit(&hit))
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// Back / system navigation. Returns actions; an empty list means the shell
    /// should handle back itself (e.g. exit the app).
    pub fn back(&mut self, page_id: i32) -> Vec<UiAction> {
        match page_id {
            PAGE_AGENT => {
                if self.switcher_open {
                    self.switcher_open = false;
                    return Vec::new();
                }
                if self.agent.consume_back() {
                    return Vec::new();
                }
                if self.agent.panel() != OpenPanel::None {
                    self.agent.close_panel();
                    return Vec::new();
                }
                if self.agent.prompt().is_some() {
                    return self.agent.respond_prompt(None).into_iter().collect();
                }
                Vec::new()
            }
            PAGE_FILES => {
                // Level-by-level exit through the overlay stack.
                self.files.back();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Advance a vertical pan (dp) on the agent timeline.
    pub fn pan_agent(&mut self, dy: f32) {
        self.agent.scroll_mut().apply_delta(dy);
    }

    /// Apply a drag delta (dp) to the active file-manager pane. The file page
    /// absorbs the gesture so the outer screen pager must not advance.
    pub fn pan_files(&mut self, dx: f32, dy: f32) {
        self.files.pan(dx, dy);
    }

    /// Touch-down on the file page: if the point lands on the dual-pane divider,
    /// start a split-ratio drag; otherwise the active list scrolls on pan.
    pub fn files_pan_start(&mut self, point: Point) {
        if self.files.dual_pane() && self.files.divider_hit(point) {
            self.files.set_divider_dragging(true);
        }
    }

    /// Touch-up ends an in-flight divider drag.
    pub fn files_pan_end(&mut self) {
        self.files.set_divider_dragging(false);
    }

    /// Adjust the dual-pane split ratio by a horizontal delta in dp.
    pub fn files_drag_divider(&mut self, dx: f32) {
        self.files.adjust_split(dx);
    }

    // ---- IME bridge (agent input editor) -------------------------------------

    /// The editor the soft keyboard currently targets: the focused setup/settings
    /// form field when the form owns the keyboard, otherwise the main input.
    fn form_editor(&mut self) -> Option<&mut TextEditorState> {
        self.agent.active_editor()
    }

    /// Files overlay editor backing the focused auxiliary field, if any.
    fn files_editor(&mut self) -> Option<&mut TextEditorState> {
        match self.files.overlay_mut().current_mut()? {
            FilesOverlayKind::Editor(state) => Some(state.active_editor()),
            FilesOverlayKind::Hex(state) => state.active_editor(),
            FilesOverlayKind::Rename(state) => state.active_editor(),
            _ => None,
        }
    }

    /// Read-only view of the files overlay focused field editor.
    fn files_editor_text(&self) -> Option<&TextEditorState> {
        match self.files.overlay().current()? {
            FilesOverlayKind::Editor(state) => Some(state.active_editor_text()),
            FilesOverlayKind::Hex(state) => state.active_editor_text(),
            FilesOverlayKind::Rename(state) => state.active_editor_text(),
            _ => None,
        }
    }

    /// IME: start or update the composing range.
    pub fn ime_set_composing(&mut self, text: &str, cursor_offset: usize) {
        let now = self.agent.now_ms();
        if let Some(editor) = self.files_editor() {
            editor.set_composing(text, cursor_offset, now);
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.set_composing(text, cursor_offset, now),
            None => self
                .agent
                .input_mut()
                .set_composing(text, cursor_offset, now),
        }
    }

    /// IME: commit composing / replacement text.
    pub fn ime_commit(&mut self, text: &str) {
        let now = self.agent.now_ms();
        if let Some(editor) = self.files_editor() {
            editor.commit_composing(text, now);
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.commit_composing(text, now),
            None => self.agent.input_mut().commit_composing(text, now),
        }
    }

    /// IME: finish composition without committing extra text.
    pub fn ime_finish_composing(&mut self) {
        if let Some(editor) = self.files_editor() {
            editor.finish_composing();
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.finish_composing(),
            None => self.agent.input_mut().finish_composing(),
        }
    }

    /// IME: delete surrounding text by codepoint count.
    pub fn ime_delete_surrounding(&mut self, before: usize, after: usize) {
        let now = self.agent.now_ms();
        if let Some(editor) = self.files_editor() {
            editor.delete_surrounding_text(before, after, now);
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.delete_surrounding_text(before, after, now),
            None => self
                .agent
                .input_mut()
                .delete_surrounding_text(before, after, now),
        }
    }

    /// IME: insert text at the caret.
    pub fn ime_insert(&mut self, text: &str) {
        let now = self.agent.now_ms();
        if let Some(editor) = self.files_editor() {
            editor.insert_text(text, now);
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.insert_text(text, now),
            None => self.agent.input_mut().insert_text(text, now),
        }
    }

    /// IME: move the caret to a byte offset.
    pub fn ime_move_cursor(&mut self, index: usize) {
        if let Some(editor) = self.files_editor() {
            editor.set_cursor(index);
            return;
        }
        match self.form_editor() {
            Some(editor) => editor.set_cursor(index),
            None => self.agent.input_mut().set_cursor(index),
        }
    }

    /// Text before the caret (IME context).
    pub fn ime_text_before_cursor(&self) -> &str {
        if let Some(editor) = self.files_editor_text() {
            return editor.text_before_cursor();
        }
        match self.agent.active_editor_text() {
            Some(editor) => editor.text_before_cursor(),
            None => self.agent.input().text_before_cursor(),
        }
    }

    /// Text after the caret (IME context).
    pub fn ime_text_after_cursor(&self) -> &str {
        if let Some(editor) = self.files_editor_text() {
            return editor.text_after_cursor();
        }
        match self.agent.active_editor_text() {
            Some(editor) => editor.text_after_cursor(),
            None => self.agent.input().text_after_cursor(),
        }
    }

    /// Current editor text.
    pub fn ime_text(&self) -> &str {
        if let Some(editor) = self.files_editor_text() {
            return editor.text();
        }
        match self.agent.active_editor_text() {
            Some(editor) => editor.text(),
            None => self.agent.input().text(),
        }
    }

    // ---- Host-fed reference data ------------------------------------------------

    /// Replace the model picker options (host settings).
    pub fn set_model_options(&mut self, options: Vec<ModelOption>) {
        self.agent.set_model_options(options);
    }

    /// Replace the historical session list (reply to `ListSessions`).
    pub fn set_session_list(&mut self, sessions: Vec<agent_protocol::SessionIndexEntry>) {
        self.agent.set_session_list(sessions);
    }

    /// Replace the registered tool list (reply to `ListRegisteredTools`).
    pub fn set_tool_list(&mut self, tools: Vec<agent_protocol::RegisteredToolInfo>) {
        self.agent.set_tool_list(tools);
    }

    /// Feed entries to a files pane.
    pub fn set_files_entries(&mut self, pane: usize, path: Vec<String>, entries: Vec<FileEntry>) {
        self.files.set_entries(pane, path, entries);
    }

    /// Set the files quick-link bookmarks.
    pub fn set_files_quick_links(&mut self, links: Vec<QuickLink>) {
        self.files.set_quick_links(links);
    }

    // ---- Files overlay feeds ---------------------------------------------------

    /// Feed the standalone file preview snapshot and open the preview overlay.
    pub fn set_files_preview(&mut self, info: PreviewInfo) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Preview(info));
    }

    /// Feed the text editor snapshot and open the editor overlay.
    pub fn set_files_editor(&mut self, feed: EditorFeed) {
        let state = files::editor::EditorState::from_feed(feed, self.agent.now_ms());
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Editor(state));
    }

    /// Feed a HEX chunk and open the HEX editor overlay.
    pub fn set_files_hex(&mut self, feed: HexFeed) {
        let state = files::hex::HexState::from_feed(feed);
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Hex(state));
    }

    /// Feed the archive virtual directory and open the archive browser overlay.
    pub fn set_files_archive(&mut self, feed: ArchiveFeed) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Archive(feed));
    }

    /// Feed the APK manifest summary and open the APK info overlay.
    pub fn set_files_apk_info(&mut self, info: ApkInfo) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::ApkInfo(info));
    }

    /// Feed the toolchain tool list and open the workbench overlay.
    pub fn set_files_toolchain(&mut self, tools: Vec<ToolchainTool>) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Toolchain(tools));
    }

    /// Feed the installed-app list and open the apps overlay.
    pub fn set_files_apps(&mut self, apps: Vec<AppEntry>) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Apps(apps));
    }

    /// Feed the JADX source tree and open the tree browser overlay.
    pub fn set_files_jadx(&mut self, feed: JadxFeed) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Jadx(feed));
    }

    /// Feed the background task list and open the task center overlay.
    pub fn set_files_tasks(&mut self, tasks: Vec<TaskView>) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Tasks(tasks));
    }

    /// Feed the pending conflict; `None` closes the conflict overlay.
    pub fn set_files_conflict(&mut self, info: Option<ConflictInfo>) {
        match info {
            Some(info) => self
                .files
                .overlay_mut()
                .set_or_open(FilesOverlayKind::Conflict(info)),
            None => {
                if matches!(
                    self.files.overlay().current(),
                    Some(FilesOverlayKind::Conflict(_))
                ) {
                    self.files.back();
                }
            }
        }
    }

    /// Feed the trash listing and open the trash overlay.
    pub fn set_files_trash(&mut self, entries: Vec<TrashEntry>) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Trash(entries));
    }

    /// Feed the batch-rename rule and before/after previews.
    pub fn set_files_rename(&mut self, rule: RenameRule, previews: Vec<RenamePreview>) {
        let state = RenameState::from_feed(rule, previews);
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Rename(state));
    }

    /// Feed the permission / channel status card.
    pub fn set_files_channel(&mut self, info: ChannelInfo) {
        self.files
            .overlay_mut()
            .set_or_open(FilesOverlayKind::Channel(info));
    }

    /// `fm_show` reveal: navigate the active files pane to `path`, highlight the
    /// named entries. Returns `RequestPageSwitch(3)` when `focus` is set.
    pub fn files_reveal(
        &mut self,
        path: Vec<String>,
        selected: Vec<String>,
        focus: bool,
    ) -> Vec<UiAction> {
        let selected: std::collections::HashSet<String> = selected.into_iter().collect();
        self.files.reveal(path, selected, focus);
        if focus {
            vec![UiAction::RequestPageSwitch(PAGE_FILES)]
        } else {
            Vec::new()
        }
    }

    /// Add a file path as an attachment chip to the agent input bar (hand-to-agent
    /// round trip). The chip is removable on the agent screen.
    pub fn add_agent_attachment(&mut self, path: String) {
        self.agent.add_attachment(path);
    }

    /// Feed the open browser tab list.
    pub fn set_browser_tabs(&mut self, tabs: Vec<BrowserTabView>) {
        self.browser_panel.set_tabs(tabs);
    }

    /// Set the browser bookmarks.
    pub fn set_browser_bookmarks(&mut self, links: Vec<QuickLink>) {
        self.browser_panel.set_bookmarks(links);
    }

    /// Feed terminal sessions.
    pub fn set_terminal_sessions(&mut self, sessions: Vec<TerminalSessionView>) {
        self.terminal.set_sessions(sessions);
    }

    /// Push current page metadata to the browser chrome bars.
    pub fn set_browser_page(&mut self, url: String, title: String, secure: bool) {
        self.browser_top
            .set_page(url.clone(), title.clone(), secure);
        self.browser_bottom.set_page(url, title, secure);
    }

    /// Update browser navigation availability.
    pub fn set_browser_navigable(&mut self, can_back: bool, can_forward: bool) {
        self.browser_top.set_navigable(can_back, can_forward);
        self.browser_bottom.set_navigable(can_back, can_forward);
    }

    /// Mark whether a usable model configuration exists; while required the
    /// agent surface shows the first-run provider setup card.
    pub fn set_setup_required(&mut self, required: bool) {
        self.agent.set_setup_required(required);
    }

    /// Feed the persisted provider summary for the settings panel.
    pub fn set_settings_summary(
        &mut self,
        provider: String,
        model: String,
        base_url: String,
        has_api_key: bool,
    ) {
        self.agent
            .set_settings_summary(provider, model, base_url, has_api_key);
    }

    /// Replace the installed skill list shown by the skills panel.
    pub fn set_skill_list(&mut self, skills: Vec<SkillListItem>) {
        self.agent.set_skill_list(skills);
    }

    /// Feed a skill's full text back after a `RequestSkillContent` round trip.
    pub fn set_skill_content(&mut self, content: Option<(String, String)>) {
        self.agent.set_skill_content(content);
    }

    /// Open the panel named by a runtime `uiAction` string. Returns `false` for
    /// unknown action names; the current panel stays open in that case.
    pub fn open_panel_for_action(&mut self, action: &str) -> bool {
        self.agent.open_panel_for_action(action)
    }

    // ---- Files facade accessors ---------------------------------------------------

    /// Select every entry in the given pane.
    pub fn files_select_all(&mut self, pane: usize) {
        self.files.select_all_in_pane(pane);
    }

    /// Invert the selection in the given pane.
    pub fn files_invert_selection(&mut self, pane: usize) {
        self.files.invert_in_pane(pane);
    }

    /// Clear the selection in the given pane.
    pub fn files_clear_selection(&mut self, pane: usize) {
        self.files.clear_selection_in_pane(pane);
    }

    /// Enter / leave multi-select mode (clearing the selection on exit).
    pub fn files_set_multi_select(&mut self, on: bool) {
        self.files.set_multi_select(on);
    }

    /// Toggle single / dual pane mode.
    pub fn files_toggle_dual_pane(&mut self) {
        self.files.toggle_dual_pane();
    }

    /// Set the files filter text; `None` closes the search bar.
    pub fn files_set_search(&mut self, text: Option<String>) {
        self.files.set_search_opt(text);
    }

    // ---- Terminal facade accessors -----------------------------------------------

    /// Switch the terminal chrome to the session at `index`; reports the active
    /// session when the index was valid.
    pub fn terminal_switch(&mut self, index: usize) -> Option<usize> {
        self.terminal.switch(index)
    }

    // ---- Browser facade accessors ------------------------------------------------

    /// Replace the address-bar draft on the overview panel.
    pub fn browser_set_address(&mut self, text: String) {
        self.browser_panel.set_address_text(text);
    }

    /// Report the browser service process state and resident memory.
    pub fn browser_set_process_status(&mut self, alive: bool, memory_mb: Option<u64>) {
        self.browser_panel.set_process_status(alive, memory_mb);
    }

    // ---- Preferences facade --------------------------------------------------------

    /// Rebuild the resolved theme after a preference / system dark-mode change.
    pub fn set_theme_mode(&mut self, mode: ThemeMode, system_is_dark: bool) {
        self.prefs.theme_mode = mode;
        self.theme = Theme::derive(mode, system_is_dark, &self.prefs);
        self.theme_dirty = true;
    }

    // ---- Accessors for tests / shell inspection ---------------------------------

    /// Access the agent page state.
    pub fn agent(&self) -> &AgentPage {
        &self.agent
    }

    /// Access the files page state.
    pub fn files(&self) -> &FilesPage {
        &self.files
    }

    /// Access the browser overview panel state.
    pub fn browser_panel(&self) -> &BrowserPanelPage {
        &self.browser_panel
    }

    /// Whether the page layer wants another frame soon.
    pub fn needs_redraw(&self) -> bool {
        self.agent.is_running() || !self.agent.toasts().is_empty() || self.switcher_open
    }

    /// Current resolved theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Rectangle (dp) the host must mount the WebView into, between the fullscreen
    /// browser top and bottom chrome bars. WebView scroll offset remains owned by
    /// the host WebView; this layer only reports the chrome-bounded content rect.
    pub fn browser_webview_rect(&self, width_dp: f32, height_dp: f32) -> Rect {
        make_rect(
            0.0,
            BROWSER_TOP_BAR_H,
            width_dp,
            (height_dp - BROWSER_BOTTOM_BAR_H).max(BROWSER_TOP_BAR_H),
        )
    }

    // ---- Hit dispatch ------------------------------------------------------------

    fn dispatch_agent_hit(&mut self, hit: &AgentHit) -> Vec<UiAction> {
        let mut out = Vec::new();
        match hit {
            AgentHit::OpenSwitcher => self.switcher_open = true,
            AgentHit::OpenSession => {
                self.agent.open_panel(OpenPanel::SessionDrawer);
                out.push(UiAction::SendCommand(
                    agent_protocol::AgentCommand::ListSessions {
                        limit: Some(30),
                        offset: Some(0),
                    },
                ));
            }
            AgentHit::OpenModel => self.agent.open_panel(OpenPanel::ModelPicker),
            AgentHit::OpenThinking => self.agent.open_panel(OpenPanel::ThinkingPicker),
            AgentHit::OpenTools => {
                self.agent.open_panel(OpenPanel::ToolPanel);
                out.push(UiAction::SendCommand(
                    agent_protocol::AgentCommand::ListRegisteredTools,
                ));
            }
            AgentHit::OpenMenu => self.agent.open_panel(OpenPanel::Menu),
            AgentHit::Send => {
                if let Some(action) = self.agent.send_input() {
                    out.push(action);
                }
            }
            AgentHit::Abort => out.push(self.agent.abort()),
            AgentHit::QueueChip { queue, index } => {
                if let Some(action) = self.agent.remove_queued(*queue, *index) {
                    out.push(action);
                }
            }
            AgentHit::CardToggle(id) => self.agent.toggle_card(id),
            AgentHit::PanelBackdrop => self.agent.close_panel(),
            AgentHit::ModelOption(index) => {
                if let Some(action) = self.agent.select_model(*index) {
                    out.push(action);
                }
            }
            AgentHit::ThinkingOption(level) => {
                if let Some(action) = self.agent.select_thinking(*level) {
                    out.push(action);
                }
            }
            AgentHit::SessionEntry(index) => {
                if let Some(action) = self.agent.resume_session(*index) {
                    out.push(action);
                }
            }
            AgentHit::TreeEntry(index) => {
                if let Some(action) = self.agent.navigate_tree(*index) {
                    out.push(action);
                }
            }
            AgentHit::ToolToggle(index) => {
                if let Some(action) = self.agent.toggle_tool(*index) {
                    out.push(action);
                }
            }
            AgentHit::NewSession => out.push(self.agent.new_session()),
            AgentHit::Compact => out.push(self.agent.compact()),
            AgentHit::RetryContinue => out.push(self.agent.retry_continue()),
            AgentHit::AttachmentRemove(index) => self.agent.remove_attachment(*index),
            AgentHit::PromptOption(index) => {
                if let Some(action) = self.agent.respond_prompt(Some(*index)) {
                    out.push(action);
                }
            }
            AgentHit::PromptCancel => {
                if let Some(action) = self.agent.respond_prompt(None) {
                    out.push(action);
                }
            }
            AgentHit::SegmentSteer => self.agent.set_send_mode(SendMode::Steer),
            AgentHit::SegmentFollowUp => self.agent.set_send_mode(SendMode::FollowUp),
            AgentHit::CompactionToggle(id) => self.agent.toggle_compaction(id),
            AgentHit::ThinkingToggle(_) => {}
            AgentHit::SwitcherEntry(page_id) => {
                self.switcher_open = false;
                out.push(UiAction::RequestPageSwitch(*page_id));
            }
            AgentHit::SetupApi(api) => self.agent.set_setup_api(*api),
            AgentHit::SetupFieldHit(field) => self.agent.focus_setup_field(*field),
            AgentHit::SetupSave => {
                if let Some(action) = self.agent.submit_provider_setup() {
                    out.push(action);
                }
            }
            AgentHit::SettingsClose => {
                self.agent.dismiss_setup();
                out.push(UiAction::ClosePanel);
            }
            AgentHit::SkillEntry(index) => {
                if let Some(action) = self.agent.request_skill(*index) {
                    out.push(action);
                }
            }
            AgentHit::SkillDetailBack => self.agent.leave_skill_detail(),
        }
        out
    }

    fn dispatch_terminal_hit(&mut self, hit: &TerminalHit) -> Vec<UiAction> {
        let mut out = Vec::new();
        match hit {
            TerminalHit::Switch(index) => {
                if self.terminal.switch(*index).is_some() {
                    out.push(UiAction::TerminalSwitch(*index));
                }
            }
            TerminalHit::New => out.push(UiAction::TerminalNew),
            TerminalHit::Menu => {}
            TerminalHit::ExtraKey(label) => out.push(UiAction::TerminalKey(label.clone())),
        }
        out
    }

    fn dispatch_files_hit(&mut self, hit: &FilesHit) -> Vec<UiAction> {
        let mut out = Vec::new();
        match hit {
            FilesHit::EntryOpen { pane, index } => {
                let entry = self.files.open_entry(*pane, *index).cloned();
                if let Some(entry) = entry {
                    if entry.kind == FileKind::Folder {
                        let path = self
                            .files
                            .pane(*pane)
                            .map(|p| p.path.clone())
                            .unwrap_or_default();
                        let mut next = path;
                        next.push(entry.name.clone());
                        out.push(UiAction::FilesNavigate {
                            pane: *pane,
                            path: next.join("/"),
                        });
                    } else {
                        let path = self
                            .files
                            .pane(*pane)
                            .map(|p| p.path_string())
                            .unwrap_or_default();
                        let full = if path.ends_with('/') {
                            format!("{path}{}", entry.name)
                        } else {
                            format!("{path}/{}", entry.name)
                        };
                        out.push(UiAction::OpenFilePreview(full));
                    }
                }
            }
            FilesHit::EntryToggleSelect { pane, index } => {
                self.files.focus_pane(*pane);
                self.files.toggle_entry(*index);
            }
            FilesHit::Breadcrumb(depth) => {
                let pane = self.files.active_pane();
                let path = self
                    .files
                    .pane(pane)
                    .map(|p| p.path.clone())
                    .unwrap_or_default();
                let truncated: Vec<String> = path.into_iter().take(*depth + 1).collect();
                out.push(UiAction::FilesNavigate {
                    pane,
                    path: truncated.join("/"),
                });
            }
            FilesHit::QuickLink(index) => {
                if let Some(link) = self.files.quick_links().get(*index) {
                    out.push(UiAction::FilesNavigate {
                        pane: self.files.active_pane(),
                        path: link.path.clone(),
                    });
                }
            }
            FilesHit::NewFile => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::NewFile,
                indices: Vec::new(),
            }),
            FilesHit::NewFolder => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::NewFolder,
                indices: Vec::new(),
            }),
            FilesHit::NewLink => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::NewLink,
                indices: Vec::new(),
            }),
            FilesHit::Search => self.files.toggle_search(),
            FilesHit::TogglePane => self.files.toggle_dual_pane(),
            FilesHit::SelectAll => self.files.select_all(),
            FilesHit::InvertSelection => self.files.invert_selection(),
            FilesHit::Delete => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::Delete,
                indices: selected_indices(&self.files),
            }),
            FilesHit::Compress => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::Compress,
                indices: selected_indices(&self.files),
            }),
            FilesHit::Share => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::Share,
                indices: selected_indices(&self.files),
            }),
            FilesHit::Properties => out.push(UiAction::FilesOperation {
                pane: self.files.active_pane(),
                op: FilesOp::Properties,
                indices: selected_indices(&self.files),
            }),
            FilesHit::HandToAgent => {
                let indices = selected_indices(&self.files);
                let paths = self.attach_selection_to_agent();
                out.push(UiAction::FilesOperation {
                    pane: self.files.active_pane(),
                    op: FilesOp::HandToAgent,
                    indices,
                });
                for path in paths {
                    out.push(UiAction::InsertAgentAttachment { path });
                }
            }
            FilesHit::CopyToOpposite => out.push(UiAction::FilesTransferAcrossPanes {
                pane: self.files.active_pane(),
                indices: selected_indices(&self.files),
                op: TransferOp::Copy,
            }),
            FilesHit::MoveToOpposite => out.push(UiAction::FilesTransferAcrossPanes {
                pane: self.files.active_pane(),
                indices: selected_indices(&self.files),
                op: TransferOp::Move,
            }),
        }
        out
    }

    /// Attach the active pane selection as agent input attachment chips.
    fn attach_selection_to_agent(&mut self) -> Vec<String> {
        let pane = self.files.active_pane();
        let Some(pane) = self.files.pane(pane).cloned() else {
            return Vec::new();
        };
        let base = pane.path_string();
        let mut paths = Vec::new();
        for &i in pane.selected.iter() {
            if let Some(entry) = pane.entries.get(i) {
                let full = if base.ends_with('/') {
                    format!("{base}{}", entry.name)
                } else {
                    format!("{base}/{}", entry.name)
                };
                self.agent.add_attachment(full.clone());
                paths.push(full);
            }
        }
        paths
    }

    fn dispatch_files_overlay_hit(&mut self, hit: &FilesOverlayHit) -> Vec<UiAction> {
        let mut out = Vec::new();
        let now = self.agent.now_ms();

        match hit {
            FilesOverlayHit::Back => {
                self.files.back();
            }

            // ---- Preview ----------------------------------------------------
            FilesOverlayHit::OpenInEditor => {
                if let Some(FilesOverlayKind::Preview(p)) = self.files.overlay().current() {
                    out.push(UiAction::FilesOpenEditor {
                        path: p.path.clone(),
                    });
                }
            }
            FilesOverlayHit::OpenInHex => {
                if let Some(FilesOverlayKind::Preview(p)) = self.files.overlay().current() {
                    out.push(UiAction::FilesOpenHex {
                        path: p.path.clone(),
                    });
                }
            }
            FilesOverlayHit::HandToAgent => {
                if let Some(FilesOverlayKind::Preview(p)) = self.files.overlay().current() {
                    self.agent.add_attachment(p.path.clone());
                    out.push(UiAction::InsertAgentAttachment {
                        path: p.path.clone(),
                    });
                }
            }
            FilesOverlayHit::Share => {
                if let Some(FilesOverlayKind::Preview(p)) = self.files.overlay().current() {
                    out.push(UiAction::FilesOperation {
                        pane: self.files.active_pane(),
                        op: FilesOp::Share,
                        indices: vec![],
                    });
                    let _ = p;
                }
            }

            // ---- Text editor -------------------------------------------------
            FilesOverlayHit::EditorUndo => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.undo();
                }
            }
            FilesOverlayHit::EditorRedo => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.redo();
                }
            }
            FilesOverlayHit::EditorFind => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus_field(files::editor::EditorFocus::Find);
                    state.find_next();
                    out.push(UiAction::FilesEditorSearch {
                        action: EditorSearchAction::FindNext,
                        query: state.find.text().to_string(),
                        replacement: state.replace.text().to_string(),
                        replace_all: false,
                    });
                }
            }
            FilesOverlayHit::EditorReplace => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus_field(files::editor::EditorFocus::Replace);
                    state.replace_current(now);
                    out.push(UiAction::FilesEditorSearch {
                        action: EditorSearchAction::Replace,
                        query: state.find.text().to_string(),
                        replacement: state.replace.text().to_string(),
                        replace_all: false,
                    });
                }
            }
            FilesOverlayHit::EditorReplaceAll => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus_field(files::editor::EditorFocus::Replace);
                    state.replace_all(now);
                    out.push(UiAction::FilesEditorSearch {
                        action: EditorSearchAction::ReplaceAll,
                        query: state.find.text().to_string(),
                        replacement: state.replace.text().to_string(),
                        replace_all: true,
                    });
                }
            }
            FilesOverlayHit::EditorGoto => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus_field(files::editor::EditorFocus::Goto);
                    let line = state.goto.text().trim().parse::<usize>().unwrap_or(0);
                    state.goto_line(line);
                    out.push(UiAction::FilesEditorGotoLine { line });
                }
            }
            FilesOverlayHit::EditorSave | FilesOverlayHit::EditorSaveAs => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    out.push(UiAction::FilesEditorSave {
                        path: state.feed.path.clone(),
                        target_path: String::new(),
                        text: state.text().to_string(),
                        encoding: state.encoding.clone(),
                        newline: state.newline.clone(),
                    });
                }
            }
            FilesOverlayHit::EditorInsertSymbol(symbol) => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.insert_symbol(symbol, now);
                }
            }
            FilesOverlayHit::EditorTab => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.insert_tab(now);
                }
            }
            FilesOverlayHit::EditorLeft => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.move_left();
                }
            }
            FilesOverlayHit::EditorRight => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.move_right();
                }
            }
            FilesOverlayHit::EditorHome => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.move_home();
                }
            }
            FilesOverlayHit::EditorEnd => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.move_end();
                }
            }
            FilesOverlayHit::EditorFocusField(proxy) => {
                if let Some(FilesOverlayKind::Editor(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus_field(files::editor::EditorFocus::from(*proxy));
                }
            }

            // ---- HEX editor --------------------------------------------------
            FilesOverlayHit::HexSave | FilesOverlayHit::HexSaveAs => {
                if let Some(FilesOverlayKind::Hex(state)) = self.files.overlay_mut().current_mut() {
                    out.push(UiAction::FilesHexSave {
                        path: state.feed.path.clone(),
                        target_path: String::new(),
                        bytes: state.working().to_vec(),
                    });
                }
            }
            FilesOverlayHit::HexJump => {
                if let Some(FilesOverlayKind::Hex(state)) = self.files.overlay_mut().current_mut() {
                    state.apply_jump();
                }
            }
            FilesOverlayHit::HexSearch => {
                if let Some(FilesOverlayKind::Hex(state)) = self.files.overlay_mut().current_mut() {
                    state.find_next();
                }
            }
            FilesOverlayHit::HexNext => {
                if let Some(FilesOverlayKind::Hex(state)) = self.files.overlay_mut().current_mut() {
                    let offset = state.feed.offset + state.working.len() as u64;
                    out.push(UiAction::FilesHexRequestChunk {
                        path: state.feed.path.clone(),
                        offset,
                    });
                }
            }
            FilesOverlayHit::HexCell { index } => {
                if let Some(FilesOverlayKind::Hex(state)) = self.files.overlay_mut().current_mut() {
                    state.select(*index);
                    state.clear_pending();
                }
            }

            // ---- Archive ------------------------------------------------------
            FilesOverlayHit::ArchiveEntryOpen { index } => {
                if let Some(FilesOverlayKind::Archive(feed)) = self.files.overlay().current() {
                    if let Some(entry) = feed.entries.get(*index) {
                        if entry.is_dir {
                            out.push(UiAction::FilesArchiveEnter {
                                archive: feed.archive.clone(),
                                entry: entry.name.clone(),
                            });
                        } else {
                            out.push(UiAction::FilesArchivePreview {
                                archive: feed.archive.clone(),
                                entry: entry.name.clone(),
                            });
                        }
                    }
                }
            }
            FilesOverlayHit::ArchiveBack => {
                self.files.back();
            }
            FilesOverlayHit::ArchiveExtract | FilesOverlayHit::ArchiveExtractHere => {
                if let Some(FilesOverlayKind::Archive(feed)) = self.files.overlay().current() {
                    out.push(UiAction::FilesArchiveExtract {
                        archive: feed.archive.clone(),
                        indices: Vec::new(),
                        target_dir: String::new(),
                        keep_structure: true,
                    });
                }
            }
            FilesOverlayHit::ArchivePreviewEntry { index } => {
                if let Some(FilesOverlayKind::Archive(feed)) = self.files.overlay().current() {
                    if let Some(entry) = feed.entries.get(*index) {
                        out.push(UiAction::FilesArchivePreview {
                            archive: feed.archive.clone(),
                            entry: entry.name.clone(),
                        });
                    }
                }
            }

            // ---- Toolchain / apps ---------------------------------------------
            FilesOverlayHit::ToolRun { op } => {
                out.push(UiAction::FilesToolchainRun {
                    op: *op,
                    target: None,
                    clone_label: None,
                    clone_suffix: None,
                });
            }
            FilesOverlayHit::ToolInstall { index } => {
                if let Some(FilesOverlayKind::Toolchain(tools)) = self.files.overlay().current() {
                    if let Some(tool) = tools.get(*index) {
                        out.push(UiAction::FilesToolchainInstall {
                            tool: tool.install_package.clone(),
                        });
                    }
                }
            }
            FilesOverlayHit::AppOpen { index } => {
                if let Some(FilesOverlayKind::Apps(apps)) = self.files.overlay().current() {
                    if let Some(app) = apps.get(*index) {
                        out.push(UiAction::FilesToolchainRun {
                            op: ToolchainOp::InspectApp,
                            target: Some(app.package.clone()),
                            clone_label: None,
                            clone_suffix: None,
                        });
                    }
                }
            }
            FilesOverlayHit::AppExtract { index } => {
                if let Some(FilesOverlayKind::Apps(apps)) = self.files.overlay().current() {
                    if let Some(app) = apps.get(*index) {
                        out.push(UiAction::FilesToolchainRun {
                            op: ToolchainOp::ExtractApk,
                            target: Some(app.package.clone()),
                            clone_label: None,
                            clone_suffix: None,
                        });
                    }
                }
            }

            // ---- JADX tree -----------------------------------------------------
            FilesOverlayHit::JadxToggle { index } => {
                self.files.toggle_jadx_node(*index);
            }
            FilesOverlayHit::JadxFileOpen { index } => {
                if let Some(FilesOverlayKind::Jadx(feed)) = self.files.overlay().current() {
                    if let Some(node) = feed.root.get(*index) {
                        out.push(UiAction::FilesToolchainRun {
                            op: ToolchainOp::ViewTree,
                            target: node.file_path.clone(),
                            clone_label: None,
                            clone_suffix: None,
                        });
                    }
                }
            }
            FilesOverlayHit::JadxCopy => {
                if let Some(FilesOverlayKind::Jadx(feed)) = self.files.overlay().current() {
                    if let Some(file) = &feed.open_file {
                        out.push(UiAction::CopyToClipboard(file.content.clone()));
                    }
                }
            }

            // ---- Task center ----------------------------------------------------
            FilesOverlayHit::TaskPause { id } => out.push(UiAction::FilesTaskControl {
                task_id: id.clone(),
                op: TaskOp::Pause,
            }),
            FilesOverlayHit::TaskResume { id } => out.push(UiAction::FilesTaskControl {
                task_id: id.clone(),
                op: TaskOp::Resume,
            }),
            FilesOverlayHit::TaskCancel { id } => out.push(UiAction::FilesTaskControl {
                task_id: id.clone(),
                op: TaskOp::Cancel,
            }),
            FilesOverlayHit::TaskDetails { id } => out.push(UiAction::FilesTaskDetails {
                task_id: id.clone(),
            }),
            FilesOverlayHit::TaskClearDone => out.push(UiAction::FilesTaskClearDone),

            // ---- Conflict -------------------------------------------------------
            FilesOverlayHit::ConflictDecision(decision) => {
                if let Some(FilesOverlayKind::Conflict(info)) = self.files.overlay().current() {
                    out.push(UiAction::FilesConflictResolve {
                        conflict_id: info.id.clone(),
                        decision: *decision,
                        apply_to_all: info.apply_to_all,
                    });
                }
            }
            FilesOverlayHit::ConflictApplyAll => {
                if let Some(FilesOverlayKind::Conflict(info)) =
                    self.files.overlay_mut().current_mut()
                {
                    info.apply_to_all = !info.apply_to_all;
                }
            }

            // ---- Trash ----------------------------------------------------------
            FilesOverlayHit::TrashEntryToggle { index } => {
                self.files.toggle_trash_entry(*index);
            }
            FilesOverlayHit::TrashRestore => {
                let selected: Vec<usize> = self.files.trash_selected().iter().copied().collect();
                self.files.clear_trash_selection();
                out.push(UiAction::FilesTrashOp {
                    op: TrashOp::Restore,
                    indices: selected,
                });
            }
            FilesOverlayHit::TrashPermanent => {
                let selected: Vec<usize> = self.files.trash_selected().iter().copied().collect();
                self.files.clear_trash_selection();
                out.push(UiAction::FilesTrashOp {
                    op: TrashOp::PermanentDelete,
                    indices: selected,
                });
            }
            FilesOverlayHit::TrashEmpty => out.push(UiAction::FilesTrashOp {
                op: TrashOp::Empty,
                indices: Vec::new(),
            }),

            // ---- Batch rename ---------------------------------------------------
            FilesOverlayHit::RenameFocus(field) => {
                if let Some(FilesOverlayKind::Rename(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.focus = *field;
                }
            }
            FilesOverlayHit::RenameToggleRegex => {
                if let Some(FilesOverlayKind::Rename(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.rule.regex = !state.rule.regex;
                }
            }
            FilesOverlayHit::RenameCase(case) => {
                if let Some(FilesOverlayKind::Rename(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    state.rule.case = *case;
                }
            }
            FilesOverlayHit::RenameExecute => {
                if let Some(FilesOverlayKind::Rename(state)) =
                    self.files.overlay_mut().current_mut()
                {
                    out.push(UiAction::FilesRenameBatchExecute { rule: state.rule() });
                }
            }
            FilesOverlayHit::RenameCancel => {
                out.push(UiAction::FilesRenameBatchCancel);
                self.files.back();
            }

            // ---- Channel guide ---------------------------------------------------
            FilesOverlayHit::ChannelRetry => out.push(UiAction::FilesChannelRetry),
        }
        out
    }

    fn dispatch_browser_hit(&mut self, hit: &BrowserHit) -> Vec<UiAction> {
        let mut out = Vec::new();
        match hit {
            BrowserHit::OpenTab(index) => {
                if let Some(tab) = self.browser_panel.tabs().get(*index) {
                    out.push(UiAction::ShowBrowserTab(tab.id.clone()));
                }
            }
            BrowserHit::CloseTab(index) => {
                if let Some(tab) = self.browser_panel.tabs().get(*index) {
                    out.push(UiAction::CloseBrowserTab(tab.id.clone()));
                }
            }
            BrowserHit::NewTab => out.push(UiAction::OpenBrowserTab {
                url: None,
                background: false,
            }),
            BrowserHit::NavigateAddress => {
                let url = self.browser_panel.address_text().to_string();
                if !url.is_empty() {
                    out.push(UiAction::OpenBrowserTab {
                        url: Some(url),
                        background: false,
                    });
                }
            }
            BrowserHit::Bookmark(index) => {
                if let Some(link) = self.browser_panel.bookmarks().get(*index) {
                    out.push(UiAction::OpenBrowserTab {
                        url: Some(link.path.clone()),
                        background: false,
                    });
                }
            }
            BrowserHit::ReleaseMemory | BrowserHit::Menu => {}
        }
        out
    }

    fn dispatch_bar_hit(&mut self, hit: &BarHit) -> Vec<UiAction> {
        let action = match hit {
            BarHit::Back => BrowserChromeAction::Back,
            BarHit::Forward => BrowserChromeAction::Forward,
            BarHit::Reload => BrowserChromeAction::Reload,
            BarHit::Bookmarks => BrowserChromeAction::Bookmarks,
            BarHit::Menu => BrowserChromeAction::Menu,
            BarHit::OpenTabs => BrowserChromeAction::OpenTabs,
            BarHit::CloseTab => BrowserChromeAction::CloseTab,
        };
        vec![UiAction::BrowserChrome(action)]
    }
}

fn selected_indices(files: &FilesPage) -> Vec<usize> {
    files
        .panes()
        .iter()
        .flat_map(|p| p.selected.iter().copied())
        .collect()
}

/// Four-screen switcher overlay rendered on top of the agent surface.
fn draw_switcher(app: &mut AgentPage, ctx: &mut Ctx, actions: &mut Vec<UiAction>) {
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.scrim);

    let entries = [
        (PAGE_AGENT, Icon::PageAgent, "Agent"),
        (PAGE_TERMINAL_CHROME, Icon::PageTerm, "Terminal"),
        (PAGE_FILES, Icon::PageFiles, "Files"),
        (PAGE_BROWSER_PANEL, Icon::PageBrowser, "Browser"),
    ];
    let cell_w = (bounds.width - ctx.spacing(4) * 2.0) / 2.0;
    let cell_h = 120.0;
    for (i, (page_id, icon, label)) in entries.iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let cell = make_rect(
            bounds.x + ctx.spacing(2) + col as f32 * (cell_w + ctx.spacing(2)),
            bounds.center().y - cell_h + row as f32 * (cell_h + ctx.spacing(2)),
            bounds.x + ctx.spacing(2) + col as f32 * (cell_w + ctx.spacing(2)) + cell_w,
            bounds.center().y + row as f32 * (cell_h + ctx.spacing(2)),
        );
        ctx.fill_round(cell, ctx.theme.dims.radius_large, ctx.theme.colors.surface);
        ctx.stroke_round(
            cell,
            ctx.theme.dims.radius_large,
            ctx.theme.colors.hairline,
            ctx.prefs.border_stroke_width_dp,
        );
        let icon_box = make_rect(
            cell.center().x - 22.0,
            cell.y + 24.0,
            cell.center().x + 22.0,
            cell.y + 68.0,
        );
        ctx.icon(*icon, icon_box, ctx.theme.colors.text_primary);
        let size = ctx.measure(label, &ctx.aux_style(), cell_w - 24.0, WrapMode::Word);
        ctx.draw_text(
            label,
            cell.center().x - size.width / 2.0,
            cell.y + 80.0,
            ctx.theme.colors.text_secondary,
            &ctx.aux_style(),
            cell_w - 24.0,
            WrapMode::Word,
        );
        app.add_hit(cell, AgentHit::SwitcherEntry(*page_id));
    }
    let _ = actions;
}
