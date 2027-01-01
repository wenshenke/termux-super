//! Agent page self-drawn view: top bar, message timeline, tool cards, queue
//! chips, input bar, overlay panels, prompt dialog and toasts.
//!
//! The view is a pure painter: it reads [`AgentPage`] state, registers hit
//! regions for taps, and emits haptic / navigation actions through the shared
//! action list.

use super::{AgentPage, OpenPanel, ProviderApi, SetupField};
use crate::action::UiAction;
use crate::agent::messages::{
    user_attachments, user_plain_text, AssistantRow, CompactionRow, Row, SystemRow, UserRow,
};
use crate::agent::toolcard::{CardStatus, ToolCard};
use crate::render::make_rect;
use crate::render::Ctx;
use agent_protocol::{QueueKind, ThinkingLevel};
use ui_core::{Icon, Rect, WrapMode};

/// Tap target registered during the last agent frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AgentHit {
    /// Four-screen switcher grid.
    OpenSwitcher,
    /// Session drawer (history / resume).
    OpenSession,
    /// Model picker panel.
    OpenModel,
    /// Thinking level picker panel.
    OpenThinking,
    /// Registered tools panel.
    OpenTools,
    /// Top-bar overflow menu.
    OpenMenu,
    /// Send / prompt button.
    Send,
    /// Abort running turn.
    Abort,
    /// Remove a queued steer / follow-up chip.
    QueueChip { queue: QueueKind, index: usize },
    /// Expand / collapse a tool card.
    CardToggle(String),
    /// Tap on the panel backdrop: close the panel.
    PanelBackdrop,
    /// Pick a model option at index.
    ModelOption(usize),
    /// Pick a thinking level.
    ThinkingOption(ThinkingLevel),
    /// Resume a session at index.
    SessionEntry(usize),
    /// Navigate to a tree branch at index.
    TreeEntry(usize),
    /// Toggle a registered tool at index.
    ToolToggle(usize),
    /// Menu action: new session.
    NewSession,
    /// Menu action: compact context.
    Compact,
    /// Menu action: retry / continue.
    RetryContinue,
    /// Remove an input attachment at index.
    AttachmentRemove(usize),
    /// Pick an extension prompt option at index.
    PromptOption(usize),
    /// Dismiss an extension prompt without answering.
    PromptCancel,
    /// Segmented control: steer (interrupting).
    SegmentSteer,
    /// Segmented control: follow-up (queued).
    SegmentFollowUp,
    /// Expand / collapse a thinking block.
    ThinkingToggle(String),
    /// Expand / collapse a compaction summary.
    CompactionToggle(String),
    /// Four-screen switcher entry for page id.
    SwitcherEntry(i32),
    /// Select a provider protocol on the setup / settings form.
    SetupApi(ProviderApi),
    /// Focus a setup / settings form field.
    SetupFieldHit(SetupField),
    /// Submit the provider setup form.
    SetupSave,
    /// Close the settings panel.
    SettingsClose,
    /// Open a skill at index from the list.
    SkillEntry(usize),
    /// Leave the skill detail view back to the list.
    SkillDetailBack,
}

/// Draw the full agent surface.
pub fn draw_page(page: &mut AgentPage, ctx: &mut Ctx, actions: &mut Vec<UiAction>) {
    page.clear_hits();
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.bg);

    let top_h = ctx.top_bar_height();
    draw_top_bar(page, ctx, bounds, top_h, actions);

    let strip_h = draw_status_strip(page, ctx, bounds, top_h);

    let input_h = measure_input_area(page, ctx);
    let message_rect = make_rect(
        bounds.x,
        top_h + strip_h,
        bounds.right(),
        bounds.bottom() - input_h,
    );
    draw_messages(page, ctx, message_rect, actions);

    if page.setup_required() {
        draw_setup_card(page, ctx, message_rect);
    } else if page.rows.is_empty() && page.prompt().is_none() {
        draw_empty_state(ctx, message_rect);
    }

    draw_input_area(
        page,
        ctx,
        make_rect(
            bounds.x,
            message_rect.bottom(),
            bounds.right(),
            bounds.bottom(),
        ),
        actions,
    );

    if page.panel() != OpenPanel::None {
        draw_panel(page, ctx, actions);
    }
    if page.prompt().is_some() {
        draw_prompt(page, ctx, actions);
    }
    draw_toasts(page, ctx, bounds);
}

// ---------------------------------------------------------------------------
// Top bar
// ---------------------------------------------------------------------------

fn draw_top_bar(
    page: &mut AgentPage,
    ctx: &mut Ctx,
    bounds: Rect,
    height: f32,
    actions: &mut Vec<UiAction>,
) {
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + height);
    ctx.fill(bar, ctx.theme.colors.bg);

    let mut x = ctx.spacing(2);
    let icon_box = make_rect(x, bar.center().y - 20.0, x + 40.0, bar.center().y + 20.0);
    ctx.icon(Icon::NavGrid, icon_box, ctx.theme.colors.text_primary);
    page.add_hit(icon_box, AgentHit::OpenSwitcher);
    x = icon_box.right() + ctx.spacing(1);

    let title = page.session_name().unwrap_or("新会话").to_string();
    let title_w = bounds.width - x - 40.0 * 3.0;
    let title_box = make_rect(x, bar.y, x + title_w, bar.bottom());
    let title_style = ctx.title_style();
    ctx.draw_text(
        &title,
        title_box.x,
        title_box.center().y - ctx.title_style().font_size / 2.0,
        ctx.theme.colors.text_primary,
        &title_style,
        title_w,
        WrapMode::None,
    );
    page.add_hit(title_box, AgentHit::OpenSession);
    x = title_box.right() + ctx.spacing(1);

    // Model capsule.
    let model_label = if page.model_id().is_empty() {
        "模型".to_string()
    } else {
        page.model_id().to_string()
    };
    let model_w = ctx
        .measure(&model_label, &ctx.aux_style(), 120.0, WrapMode::None)
        .width
        + 24.0;
    let model_box = make_rect(
        x,
        bar.center().y - 14.0,
        x + model_w.min(120.0),
        bar.center().y + 14.0,
    );
    ctx.fill_round(
        model_box,
        ctx.theme.dims.radius_small,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        &model_label,
        model_box.x + 12.0,
        model_box.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        model_box.width - 24.0,
        WrapMode::None,
    );
    page.add_hit(model_box, AgentHit::OpenModel);
    x = model_box.right() + ctx.spacing(1);

    // Thinking badge.
    let thinking_label = thinking_label(page.thinking_level());
    let think_w = ctx
        .measure(thinking_label, &ctx.tiny_style(), 80.0, WrapMode::None)
        .width
        + 16.0;
    let think_box = make_rect(
        x,
        bar.center().y - 12.0,
        x + think_w.min(80.0),
        bar.center().y + 12.0,
    );
    ctx.fill_round(
        think_box,
        ctx.theme.dims.radius_small,
        ctx.theme.colors.accent_soft,
    );
    ctx.draw_text(
        thinking_label,
        think_box.x + 8.0,
        think_box.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.accent,
        &ctx.tiny_style(),
        think_box.width - 16.0,
        WrapMode::None,
    );
    page.add_hit(think_box, AgentHit::OpenThinking);
    let _ = actions;
}

fn thinking_label(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "思考·关",
        ThinkingLevel::Low => "思考·低",
        ThinkingLevel::Medium => "思考·中",
        ThinkingLevel::High => "思考·高",
    }
}

// ---------------------------------------------------------------------------
// Extension status strip
// ---------------------------------------------------------------------------

fn draw_status_strip(page: &AgentPage, ctx: &mut Ctx, bounds: Rect, top_h: f32) -> f32 {
    if page.extension_statuses().is_empty() {
        return 0.0;
    }
    let height = 28.0;
    let strip = make_rect(
        bounds.x,
        bounds.y + top_h,
        bounds.right(),
        bounds.y + top_h + height,
    );
    ctx.fill(strip, ctx.theme.colors.surface_subtle);
    let mut x = ctx.spacing(2);
    for label in page.extension_statuses().values() {
        let w = ctx
            .measure(label, &ctx.tiny_style(), 160.0, WrapMode::None)
            .width
            + 20.0;
        let chip = make_rect(
            x,
            strip.center().y - 11.0,
            x + w.min(180.0),
            strip.center().y + 11.0,
        );
        ctx.fill_round(chip, ctx.theme.dims.radius_small, ctx.theme.colors.surface);
        ctx.draw_text(
            label,
            chip.x + 10.0,
            chip.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_secondary,
            &ctx.tiny_style(),
            chip.width - 20.0,
            WrapMode::None,
        );
        x = chip.right() + ctx.spacing(1);
    }
    height
}

// ---------------------------------------------------------------------------
// Message timeline
// ---------------------------------------------------------------------------

fn draw_messages(page: &mut AgentPage, ctx: &mut Ctx, rect: Rect, _actions: &mut Vec<UiAction>) {
    ctx.push_clip(rect);
    let scroll = page.scroll().offset;
    let mut y = rect.y + scroll;
    let max_w = rect.width - ctx.spacing(4) * 2.0;
    let x = rect.x + ctx.spacing(2);

    let rows = page.rows().to_vec();
    for row in rows {
        let row_h = match row {
            Row::User(u) => draw_user_row(ctx, &u, x, y, max_w),
            Row::Assistant(a) => draw_assistant_row(ctx, &a, x, y, max_w),
            Row::ToolCard(card) => draw_tool_card(page, ctx, &card, x, y, max_w),
            Row::SystemNotice(n) => draw_system_row(ctx, &n, x, y, max_w),
            Row::Compaction(c) => draw_compaction_row(page, ctx, &c, x, y, max_w),
            Row::Custom(custom) => {
                let text = custom.content.clone().unwrap_or(custom.custom_type.clone());
                let size = ctx.measure(&text, &ctx.aux_style(), max_w, WrapMode::Word);
                let boxed = make_rect(x, y, x + max_w, y + size.height + 16.0);
                ctx.fill_round(
                    boxed,
                    ctx.theme.dims.radius_medium,
                    ctx.theme.colors.surface_subtle,
                );
                ctx.draw_text(
                    &text,
                    boxed.x + 12.0,
                    boxed.y + 8.0,
                    ctx.theme.colors.text_secondary,
                    &ctx.aux_style(),
                    boxed.width - 24.0,
                    WrapMode::Word,
                );
                boxed.height
            }
        };
        y += row_h + ctx.spacing(2);
    }
    ctx.pop_clip();
}

fn draw_user_row(ctx: &mut Ctx, row: &UserRow, x: f32, y: f32, max_w: f32) -> f32 {
    let text = user_plain_text(&row.content);
    let attachments = user_attachments(&row.content);
    let style = ctx.body_style();
    let text_size = ctx.measure(&text, &style, max_w * 0.78, WrapMode::Word);
    let chip_h = if attachments.is_empty() {
        0.0
    } else {
        attachments.len() as f32 * 26.0
    };
    let bubble_w = (text_size.width + 24.0).min(max_w * 0.78).max(120.0);
    let bubble = make_rect(
        x + max_w - bubble_w,
        y,
        x + max_w,
        y + text_size.height + 20.0 + chip_h,
    );
    ctx.fill_round(
        bubble,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    if !text.is_empty() {
        ctx.draw_text(
            &text,
            bubble.x + 12.0,
            bubble.y + 10.0,
            ctx.theme.colors.text_primary,
            &style,
            bubble.width - 24.0,
            WrapMode::Word,
        );
    }
    let mut cy = bubble.y + 10.0 + text_size.height + 4.0;
    for span in &attachments {
        let chip = make_rect(bubble.x + 12.0, cy, bubble.right() - 12.0, cy + 22.0);
        ctx.fill_round(chip, ctx.theme.dims.radius_small, ctx.theme.colors.surface);
        ctx.draw_text(
            &span.text,
            chip.x + 8.0,
            chip.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_secondary,
            &ctx.tiny_style(),
            chip.width - 16.0,
            WrapMode::None,
        );
        cy += 26.0;
    }
    bubble.height
}

fn draw_assistant_row(ctx: &mut Ctx, row: &AssistantRow, x: f32, y: f32, max_w: f32) -> f32 {
    let start = y;
    let mut y = y;

    if row.has_thinking() {
        let header_h = 36.0;
        let header = make_rect(x, y, x + max_w, y + header_h);
        let icon_box = make_rect(
            x + 8.0,
            header.center().y - 9.0,
            x + 26.0,
            header.center().y + 9.0,
        );
        ctx.icon(Icon::ThinkingWave, icon_box, ctx.theme.colors.text_tertiary);
        ctx.draw_text(
            "思考",
            header.right() - max_w + 32.0,
            header.center().y - ctx.aux_style().font_size / 2.0,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            max_w - 60.0,
            WrapMode::None,
        );
        let chevron = make_rect(
            header.right() - 28.0,
            header.center().y - 9.0,
            header.right() - 10.0,
            header.center().y + 9.0,
        );
        ctx.icon(Icon::ChevronDown, chevron, ctx.theme.colors.text_tertiary);
        // Thinking collapse state follows the prefs auto-collapse on finish.
        y += header_h;
        if !ctx.prefs.thinking_auto_collapse || !row.done {
            let size = ctx.measure(
                &row.thinking,
                &ctx.aux_style(),
                max_w - 16.0,
                WrapMode::Word,
            );
            ctx.draw_text(
                &row.thinking,
                x + 16.0,
                y,
                ctx.theme.colors.text_secondary,
                &ctx.aux_style(),
                max_w - 16.0,
                WrapMode::Word,
            );
            y += size.height;
        }
        y += ctx.spacing(1);
    }

    if row.has_text() {
        y = draw_markdown(ctx, &row.markdown, x, y, max_w);
    }

    if let Some(error) = &row.error {
        let size = ctx.measure(error, &ctx.aux_style(), max_w, WrapMode::Word);
        ctx.draw_text(
            error,
            x,
            y,
            ctx.theme.colors.danger,
            &ctx.aux_style(),
            max_w,
            WrapMode::Word,
        );
        y += size.height;
    }

    if let Some(usage) = &row.usage {
        let meta = format!("{} 输入 · {} 输出", usage.input_tokens, usage.output_tokens);
        ctx.draw_text(
            &meta,
            x,
            y,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            max_w,
            WrapMode::None,
        );
        y += ctx.tiny_style().font_size + ctx.spacing(1);
    }

    y - start
}

fn draw_markdown(ctx: &mut Ctx, doc: &ui_core::MarkdownDoc, x: f32, y: f32, max_w: f32) -> f32 {
    let mut y = y;
    for block in &doc.blocks {
        match &block.kind {
            ui_core::BlockKind::Heading(level) => {
                let mut style = ctx.title_style();
                style.font_size = match level {
                    1 => ctx.theme.typography.title,
                    2 => ctx.theme.typography.body + 2.0,
                    _ => ctx.theme.typography.body + 1.0,
                } * ctx.font_scale();
                let text = block.plain_text();
                let size = ctx.draw_text(
                    &text,
                    x,
                    y,
                    ctx.theme.colors.text_primary,
                    &style,
                    max_w,
                    WrapMode::Word,
                );
                y += size.height + ctx.spacing(1);
            }
            ui_core::BlockKind::Paragraph => {
                let text = block.plain_text();
                let size = ctx.measure(&text, &ctx.body_style(), max_w, WrapMode::Word);
                ctx.draw_text(
                    &text,
                    x,
                    y,
                    ctx.theme.colors.text_primary,
                    &ctx.body_style(),
                    max_w,
                    WrapMode::Word,
                );
                y += size.height + ctx.spacing(1);
            }
            ui_core::BlockKind::ListItem {
                ordered,
                ordinal,
                depth,
            } => {
                let indent = 16.0 * (*depth as f32 + 1.0);
                let marker = if *ordered {
                    format!("{ordinal}.")
                } else {
                    "•".to_string()
                };
                let text = block.plain_text();
                let size = ctx.measure(
                    &text,
                    &ctx.body_style(),
                    max_w - indent - 16.0,
                    WrapMode::Word,
                );
                ctx.draw_text(
                    &marker,
                    x + indent,
                    y,
                    ctx.theme.colors.text_secondary,
                    &ctx.body_style(),
                    16.0,
                    WrapMode::None,
                );
                ctx.draw_text(
                    &text,
                    x + indent + 18.0,
                    y,
                    ctx.theme.colors.text_primary,
                    &ctx.body_style(),
                    max_w - indent - 18.0,
                    WrapMode::Word,
                );
                y += size.height + ctx.spacing(1);
            }
            ui_core::BlockKind::BlockQuote => {
                let bar = make_rect(x, y, x + 3.0, y + 20.0);
                ctx.fill(bar, ctx.theme.colors.accent);
                let text = block.plain_text();
                let size = ctx.measure(&text, &ctx.aux_style(), max_w - 16.0, WrapMode::Word);
                ctx.draw_text(
                    &text,
                    x + 16.0,
                    y,
                    ctx.theme.colors.text_secondary,
                    &ctx.aux_style(),
                    max_w - 16.0,
                    WrapMode::Word,
                );
                y += size.height + ctx.spacing(1);
            }
            ui_core::BlockKind::CodeBlock { language, code, .. } => {
                y = draw_code_block(ctx, language, code, x, y, max_w);
            }
            ui_core::BlockKind::Divider => {
                ctx.hairline_h(y + 8.0, ctx.theme.colors.hairline);
                y += 16.0;
            }
        }
    }
    y
}

fn draw_code_block(ctx: &mut Ctx, language: &str, code: &str, x: f32, y: f32, max_w: f32) -> f32 {
    let lines: Vec<&str> = code.lines().collect();
    let cap = 40usize;
    let visible: Vec<&str> = if lines.len() > cap {
        lines[lines.len() - cap..].to_vec()
    } else {
        lines
    };
    let line_h = ctx.code_style().font_size * 1.45;
    let header_h = if language.is_empty() { 0.0 } else { 26.0 };
    let body_h = visible.len() as f32 * line_h + 12.0;
    let boxed = make_rect(x, y, x + max_w, y + header_h + body_h);
    ctx.fill_round(
        boxed,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    let mut cy = boxed.y;
    if !language.is_empty() {
        ctx.draw_text(
            language,
            boxed.x + 12.0,
            cy + 6.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            max_w - 24.0,
            WrapMode::None,
        );
        cy += header_h;
    }
    ctx.push_clip(boxed);
    for line in visible {
        ctx.draw_text(
            line,
            boxed.x + 12.0,
            cy,
            ctx.theme.colors.text_primary,
            &ctx.code_style(),
            boxed.width - 24.0,
            WrapMode::None,
        );
        cy += line_h;
    }
    ctx.pop_clip();
    boxed.height
}

// ---------------------------------------------------------------------------
// Tool card
// ---------------------------------------------------------------------------

fn draw_tool_card(
    page: &mut AgentPage,
    ctx: &mut Ctx,
    card: &ToolCard,
    x: f32,
    y: f32,
    max_w: f32,
) -> f32 {
    let summary = card.summary();
    let status_color = match card.status {
        CardStatus::Running => ctx.theme.colors.warning,
        CardStatus::Success => ctx.theme.colors.success,
        CardStatus::Failed => ctx.theme.colors.danger,
    };

    let header_h = 40.0;
    let header = make_rect(x, y, x + max_w, y + header_h);
    ctx.fill_round(
        header,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface,
    );
    ctx.stroke_round(
        header,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.hairline,
        ctx.prefs.border_stroke_width_dp,
    );

    let dot_center = (header.x + 16.0, header.center().y);
    ctx.fill_circle(
        ui_core::Point::new(dot_center.0, dot_center.1),
        5.0,
        status_color,
    );

    let title_style = ctx.aux_style();
    ctx.draw_text(
        &summary.title,
        header.x + 28.0,
        header.y + 8.0,
        ctx.theme.colors.text_primary,
        &title_style,
        max_w - 120.0,
        WrapMode::None,
    );
    if !summary.meta.is_empty() {
        ctx.draw_text(
            &summary.meta,
            header.x + 28.0,
            header.y + 22.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            max_w - 120.0,
            WrapMode::None,
        );
    }
    let chevron = make_rect(
        header.right() - 28.0,
        header.center().y - 9.0,
        header.right() - 10.0,
        header.center().y + 9.0,
    );
    ctx.icon(Icon::ChevronDown, chevron, ctx.theme.colors.text_tertiary);
    page.add_hit(header, AgentHit::CardToggle(card.id.clone()));

    let mut body_h = 0.0;
    if card.expanded {
        body_h = draw_card_body(ctx, &summary, card, x, header.bottom(), max_w);
    } else if !summary.body.is_empty() || !summary.diff.is_empty() {
        let collapsed = ctx.prefs.bash_card_collapsed_lines.max(1) as usize;
        let tail = crate::details::tail_lines(&summary.body, collapsed);
        if !tail.is_empty() {
            let size = ctx.measure(&tail, &ctx.code_style(), max_w - 24.0, WrapMode::Word);
            let body_box = make_rect(
                x,
                header.bottom(),
                x + max_w,
                header.bottom() + size.height + 12.0,
            );
            ctx.fill_round(
                body_box,
                ctx.theme.dims.radius_medium,
                ctx.theme.colors.surface_subtle,
            );
            ctx.draw_text(
                &tail,
                body_box.x + 12.0,
                body_box.y + 6.0,
                ctx.theme.colors.text_secondary,
                &ctx.code_style(),
                body_box.width - 24.0,
                WrapMode::Word,
            );
            body_h = body_box.height;
        }
    }

    header_h + body_h + ctx.spacing(1)
}

fn draw_card_body(
    ctx: &mut Ctx,
    summary: &crate::agent::toolcard::CardSummary,
    card: &ToolCard,
    x: f32,
    y: f32,
    max_w: f32,
) -> f32 {
    let body_box = make_rect(x, y, x + max_w, y + 8.0);
    ctx.fill_round(
        body_box,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    let mut cy = y + 6.0;

    if !summary.diff.is_empty() {
        for row in &summary.diff {
            let color = match row.prefix {
                '+' => ctx.theme.colors.success,
                '-' => ctx.theme.colors.danger,
                _ => ctx.theme.colors.text_secondary,
            };
            let text = format!("{}{}", row.prefix, row.text);
            let size = ctx.measure(&text, &ctx.code_style(), max_w - 24.0, WrapMode::None);
            ctx.draw_text(
                &text,
                body_box.x + 12.0,
                cy,
                color,
                &ctx.code_style(),
                body_box.width - 24.0,
                WrapMode::None,
            );
            cy += size.height.max(ctx.code_style().font_size * 1.4);
        }
    } else if !summary.body.is_empty() {
        let size = ctx.measure(
            &summary.body,
            &ctx.code_style(),
            max_w - 24.0,
            WrapMode::Word,
        );
        ctx.push_clip(body_box);
        ctx.draw_text(
            &summary.body,
            body_box.x + 12.0,
            cy,
            ctx.theme.colors.text_secondary,
            &ctx.code_style(),
            body_box.width - 24.0,
            WrapMode::Word,
        );
        ctx.pop_clip();
        cy += size.height;
    }

    if !summary.tools.is_empty() {
        let chips = summary.tools.join("、");
        let size = ctx.measure(&chips, &ctx.aux_style(), max_w - 24.0, WrapMode::Word);
        ctx.draw_text(
            &chips,
            body_box.x + 12.0,
            cy,
            ctx.theme.colors.accent,
            &ctx.aux_style(),
            body_box.width - 24.0,
            WrapMode::Word,
        );
        cy += size.height;
    }

    if summary.truncated {
        let note = "输出已截断，完整日志见工具结果";
        ctx.draw_text(
            note,
            body_box.x + 12.0,
            cy,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            body_box.width - 24.0,
            WrapMode::Word,
        );
        cy += ctx.tiny_style().font_size;
    }
    if let Some(path) = &summary.full_output_path {
        ctx.draw_text(
            path,
            body_box.x + 12.0,
            cy,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            body_box.width - 24.0,
            WrapMode::None,
        );
        cy += ctx.tiny_style().font_size;
    }

    let _ = card;
    cy - y + 8.0
}

fn draw_system_row(ctx: &mut Ctx, row: &SystemRow, x: f32, y: f32, max_w: f32) -> f32 {
    let size = ctx.measure(&row.text, &ctx.tiny_style(), max_w, WrapMode::Word);
    let boxed = make_rect(x, y, x + max_w, y + size.height + 12.0);
    ctx.draw_text(
        &row.text,
        boxed.center().x - size.width / 2.0,
        boxed.y + 6.0,
        ctx.theme.colors.text_tertiary,
        &ctx.tiny_style(),
        max_w,
        WrapMode::Word,
    );
    boxed.height
}

fn draw_compaction_row(
    page: &mut AgentPage,
    ctx: &mut Ctx,
    row: &CompactionRow,
    x: f32,
    y: f32,
    max_w: f32,
) -> f32 {
    let line = make_rect(x, y + 18.0, x + max_w, y + 19.0);
    ctx.fill(line, ctx.theme.colors.hairline);
    let label = if row.expanded {
        "收起压缩摘要"
    } else {
        "上下文已压缩 · 查看摘要"
    };
    let w = ctx
        .measure(label, &ctx.tiny_style(), 200.0, WrapMode::None)
        .width
        + 24.0;
    let chip = make_rect(
        x + max_w / 2.0 - w / 2.0,
        y + 6.0,
        x + max_w / 2.0 + w / 2.0,
        y + 30.0,
    );
    ctx.fill_round(chip, chip.height / 2.0, ctx.theme.colors.surface_subtle);
    ctx.draw_text(
        label,
        chip.x + 12.0,
        chip.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        chip.width - 24.0,
        WrapMode::None,
    );
    page.add_hit(chip, AgentHit::CompactionToggle(row.id.clone()));
    if row.expanded {
        let size = ctx.measure(&row.summary, &ctx.aux_style(), max_w, WrapMode::Word);
        ctx.draw_text(
            &row.summary,
            x,
            chip.bottom() + 8.0,
            ctx.theme.colors.text_secondary,
            &ctx.aux_style(),
            max_w,
            WrapMode::Word,
        );
        return 30.0 + size.height + 8.0;
    }
    30.0
}

// ---------------------------------------------------------------------------
// Empty state
// ---------------------------------------------------------------------------

fn draw_empty_state(ctx: &mut Ctx, rect: Rect) {
    let icon_box = make_rect(
        rect.center().x - 28.0,
        rect.center().y - 48.0,
        rect.center().x + 28.0,
        rect.center().y + 8.0,
    );
    ctx.icon(Icon::PageAgent, icon_box, ctx.theme.colors.text_tertiary);
    let hint = "描述你的任务，或用 / 选择命令";
    let size = ctx.measure(hint, &ctx.aux_style(), rect.width - 48.0, WrapMode::Word);
    ctx.draw_text(
        hint,
        rect.center().x - size.width / 2.0,
        rect.center().y + 16.0,
        ctx.theme.colors.text_tertiary,
        &ctx.aux_style(),
        rect.width - 48.0,
        WrapMode::Word,
    );
}

// ---------------------------------------------------------------------------
// First-run setup card and settings form
// ---------------------------------------------------------------------------

fn draw_setup_card(page: &mut AgentPage, ctx: &mut Ctx, rect: Rect) {
    let card_w = (rect.width - ctx.spacing(4) * 2.0).min(360.0);
    let x = rect.center().x - card_w / 2.0;
    let mut cy = rect.y + ctx.spacing(3);

    ctx.draw_text(
        "连接模型",
        x,
        cy,
        ctx.theme.colors.text_primary,
        &ctx.title_style(),
        card_w,
        WrapMode::None,
    );
    cy += 34.0;
    ctx.draw_text(
        "填写协议与凭据，保存后即可开始对话",
        x,
        cy,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        card_w,
        WrapMode::Word,
    );
    cy += 30.0;

    cy = draw_provider_form(page, ctx, x, cy, card_w);

    let btn = make_rect(x, cy, x + card_w, cy + 44.0);
    ctx.fill_round(btn, ctx.theme.dims.radius_medium, ctx.theme.colors.accent);
    let label = "保存并开始";
    let size = ctx.measure(label, &ctx.aux_style(), card_w, WrapMode::None);
    ctx.draw_text(
        label,
        btn.center().x - size.width / 2.0,
        btn.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.surface,
        &ctx.aux_style(),
        card_w,
        WrapMode::None,
    );
    page.add_hit(btn, AgentHit::SetupSave);
}

/// Draw the shared provider protocol + credential form. Returns the new y.
fn draw_provider_form(page: &mut AgentPage, ctx: &mut Ctx, x: f32, mut y: f32, row_w: f32) -> f32 {
    let gap = ctx.spacing(1);
    let cap_w = (row_w - gap * 2.0) / 3.0;
    let mut cx = x;
    for (api, label) in ProviderApi::options() {
        let active = page.setup_api() == api;
        let capsule = make_rect(cx, y, cx + cap_w, y + 36.0);
        if active {
            ctx.fill_round(
                capsule,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.accent_soft,
            );
            ctx.stroke_round(
                capsule,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.accent,
                ctx.prefs.border_stroke_width_dp,
            );
        } else {
            ctx.fill_round(
                capsule,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.surface_subtle,
            );
            ctx.stroke_round(
                capsule,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.hairline,
                ctx.prefs.border_stroke_width_dp,
            );
        }
        let label_size = ctx.measure(label, &ctx.tiny_style(), cap_w - 12.0, WrapMode::None);
        ctx.draw_text(
            label,
            capsule.center().x - label_size.width / 2.0,
            capsule.center().y - ctx.tiny_style().font_size / 2.0,
            if active {
                ctx.theme.colors.accent
            } else {
                ctx.theme.colors.text_secondary
            },
            &ctx.tiny_style(),
            cap_w - 12.0,
            WrapMode::None,
        );
        page.add_hit(capsule, AgentHit::SetupApi(api));
        cx += cap_w + gap;
    }
    y += 36.0 + ctx.spacing(2);

    y = draw_form_field(
        page,
        ctx,
        SetupField::BaseUrl,
        "Base URL",
        "https://…",
        x,
        y,
        row_w,
        false,
    );
    let key_placeholder = if page.settings_summary().has_api_key {
        "已保存，留空保留"
    } else {
        "sk-…"
    };
    y = draw_form_field(
        page,
        ctx,
        SetupField::ApiKey,
        "API Key",
        key_placeholder,
        x,
        y,
        row_w,
        true,
    );
    y = draw_form_field(
        page,
        ctx,
        SetupField::ModelId,
        "模型名",
        "如 deepseek-chat",
        x,
        y,
        row_w,
        false,
    );

    if let Some(error) = page.setup_error() {
        let size = ctx.measure(error, &ctx.tiny_style(), row_w, WrapMode::Word);
        ctx.draw_text(
            error,
            x,
            y,
            ctx.theme.colors.danger,
            &ctx.tiny_style(),
            row_w,
            WrapMode::Word,
        );
        y += size.height + ctx.spacing(1);
    }
    y
}

#[allow(clippy::too_many_arguments)]
fn draw_form_field(
    page: &mut AgentPage,
    ctx: &mut Ctx,
    field: SetupField,
    label: &str,
    placeholder: &str,
    x: f32,
    y: f32,
    row_w: f32,
    masked: bool,
) -> f32 {
    let editor = page.setup_field(field);
    let focused = page.focused_field() == field;
    let boxed = make_rect(x, y + 20.0, x + row_w, y + 20.0 + 44.0);

    ctx.draw_text(
        label,
        x,
        y,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        row_w,
        WrapMode::None,
    );
    ctx.fill_round(
        boxed,
        ctx.prefs.input_corner_radius_dp,
        ctx.theme.colors.surface_subtle,
    );
    if focused {
        ctx.stroke_round(
            boxed,
            ctx.prefs.input_corner_radius_dp,
            ctx.theme.colors.accent,
            ctx.prefs.border_stroke_width_dp,
        );
    } else {
        ctx.stroke_round(
            boxed,
            ctx.prefs.input_corner_radius_dp,
            ctx.theme.colors.hairline,
            ctx.prefs.border_stroke_width_dp,
        );
    }

    let (shown, color) = if editor.text().is_empty() {
        (placeholder.to_string(), ctx.theme.colors.text_tertiary)
    } else if masked {
        (
            "•".repeat(editor.text().chars().count()),
            ctx.theme.colors.text_primary,
        )
    } else {
        (editor.text().to_string(), ctx.theme.colors.text_primary)
    };
    ctx.draw_text(
        &shown,
        boxed.x + 14.0,
        boxed.y + 13.0,
        color,
        &ctx.body_style(),
        boxed.width - 28.0,
        WrapMode::Word,
    );
    page.add_hit(boxed, AgentHit::SetupFieldHit(field));
    boxed.bottom() + 12.0
}

// ---------------------------------------------------------------------------
// Input area
// ---------------------------------------------------------------------------

fn measure_input_area(page: &AgentPage, _ctx: &Ctx) -> f32 {
    let mut h = 56.0; // input row
    if !page.attachments().is_empty() {
        h += 32.0;
    }
    h += 44.0; // quick chips row
    h
}

fn draw_input_area(page: &mut AgentPage, ctx: &mut Ctx, rect: Rect, actions: &mut Vec<UiAction>) {
    let mut y = rect.y;

    let attachments = page.attachments().to_vec();
    if !attachments.is_empty() {
        let chip_h = 28.0;
        let mut x = ctx.spacing(2);
        for (i, chip) in attachments.iter().enumerate() {
            let w = ctx
                .measure(&chip.label, &ctx.tiny_style(), 160.0, WrapMode::None)
                .width
                + 36.0;
            let boxed = make_rect(x, y + 2.0, x + w.min(180.0), y + 2.0 + chip_h);
            ctx.fill_round(
                boxed,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.surface_subtle,
            );
            ctx.draw_text(
                &chip.label,
                boxed.x + 10.0,
                boxed.center().y - ctx.tiny_style().font_size / 2.0,
                ctx.theme.colors.text_secondary,
                &ctx.tiny_style(),
                boxed.width - 30.0,
                WrapMode::None,
            );
            let close = make_rect(
                boxed.right() - 24.0,
                boxed.center().y - 8.0,
                boxed.right() - 8.0,
                boxed.center().y + 8.0,
            );
            ctx.icon(Icon::Close, close, ctx.theme.colors.text_tertiary);
            page.add_hit(close, AgentHit::AttachmentRemove(i));
            x = boxed.right() + ctx.spacing(1);
        }
        y += chip_h + 4.0;
    }

    // Queue chips (steer / follow-up waiting to be delivered).
    draw_queue_chips(page, ctx, rect.x, y, rect.width);
    if !page.steering().is_empty() || !page.follow_up().is_empty() {
        y += 30.0;
    }

    let row_h = 56.0;
    let row = make_rect(rect.x, y, rect.right(), y + row_h);

    let mut input_x = row.x + ctx.spacing(2);
    if page.is_running() {
        // Segmented steer / follow-up switch.
        let seg_w = 88.0;
        let seg = make_rect(
            input_x,
            row.center().y - 18.0,
            input_x + seg_w,
            row.center().y + 18.0,
        );
        ctx.fill_round(
            seg,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.surface_subtle,
        );
        let half = seg.width / 2.0;
        let (steer_box, follow_box) = (
            make_rect(seg.x, seg.y, seg.x + half, seg.bottom()),
            make_rect(seg.x + half, seg.y, seg.right(), seg.bottom()),
        );
        let active = page.send_mode();
        let (steer_active, follow_active) = match active {
            crate::agent::SendMode::Steer => (true, false),
            crate::agent::SendMode::FollowUp => (false, true),
        };
        if steer_active {
            ctx.fill_round(
                steer_box,
                ctx.theme.dims.radius_medium,
                ctx.theme.colors.accent_soft,
            );
        }
        if follow_active {
            ctx.fill_round(
                follow_box,
                ctx.theme.dims.radius_medium,
                ctx.theme.colors.accent_soft,
            );
        }
        ctx.draw_text(
            "插队",
            steer_box.center().x - 16.0,
            steer_box.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_primary,
            &ctx.tiny_style(),
            32.0,
            WrapMode::None,
        );
        ctx.draw_text(
            "排队",
            follow_box.center().x - 16.0,
            follow_box.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_primary,
            &ctx.tiny_style(),
            32.0,
            WrapMode::None,
        );
        page.add_hit(steer_box, AgentHit::SegmentSteer);
        page.add_hit(follow_box, AgentHit::SegmentFollowUp);
        input_x = seg.right() + ctx.spacing(1);
    }

    let input_box = make_rect(input_x, row.y + 6.0, row.right() - 52.0, row.bottom() - 6.0);
    let radius = ctx.prefs.input_corner_radius_dp;
    ctx.fill_round(input_box, radius, ctx.theme.colors.surface_subtle);
    ctx.stroke_round(
        input_box,
        radius,
        ctx.theme.colors.hairline,
        ctx.prefs.border_stroke_width_dp,
    );

    let editor = page.input();
    let text = editor.text();
    let style = ctx.body_style();
    if text.is_empty() && editor.composing().is_none() {
        ctx.draw_text(
            "输入消息…",
            input_box.x + 14.0,
            input_box.center().y - style.font_size / 2.0,
            ctx.theme.colors.text_tertiary,
            &style,
            input_box.width - 28.0,
            WrapMode::Word,
        );
    } else {
        ctx.draw_text(
            text,
            input_box.x + 14.0,
            input_box.y + 10.0,
            ctx.theme.colors.text_primary,
            &style,
            input_box.width - 28.0,
            WrapMode::Word,
        );
    }

    // Send / abort button.
    let btn = make_rect(
        row.right() - 44.0,
        row.y + 8.0,
        row.right() - 4.0,
        row.bottom() - 8.0,
    );
    if page.is_running() {
        ctx.fill_round(btn, ctx.theme.dims.radius_medium, ctx.theme.colors.danger);
        ctx.icon(Icon::Stop, btn, ctx.theme.colors.bg);
        page.add_hit(btn, AgentHit::Abort);
    } else {
        ctx.fill_round(btn, ctx.theme.dims.radius_medium, ctx.theme.colors.accent);
        ctx.icon(Icon::Send, btn, ctx.theme.colors.surface);
        page.add_hit(btn, AgentHit::Send);
    }
    let _ = actions;
}

fn draw_queue_chips(page: &mut AgentPage, ctx: &mut Ctx, x: f32, y: f32, max_w: f32) {
    let steering = page.steering().to_vec();
    let follow_up = page.follow_up().to_vec();
    let mut x = x + ctx.spacing(2);
    let mut render_queue = |queue: QueueKind, items: &[String], x: &mut f32| {
        for (i, item) in items.iter().enumerate() {
            let w = ctx
                .measure(item, &ctx.tiny_style(), 160.0, WrapMode::None)
                .width
                + 36.0;
            let boxed = make_rect(*x, y, *x + w.min(180.0), y + 26.0);
            if boxed.right() > *x + max_w {
                break;
            }
            ctx.fill_round(
                boxed,
                ctx.theme.dims.radius_small,
                ctx.theme.colors.accent_soft,
            );
            ctx.draw_text(
                item,
                boxed.x + 10.0,
                boxed.center().y - ctx.tiny_style().font_size / 2.0,
                ctx.theme.colors.accent,
                &ctx.tiny_style(),
                boxed.width - 30.0,
                WrapMode::None,
            );
            let close = make_rect(
                boxed.right() - 22.0,
                boxed.center().y - 7.0,
                boxed.right() - 8.0,
                boxed.center().y + 7.0,
            );
            ctx.icon(Icon::Close, close, ctx.theme.colors.accent);
            page.add_hit(close, AgentHit::QueueChip { queue, index: i });
            *x = boxed.right() + ctx.spacing(1);
        }
    };
    render_queue(QueueKind::Steer, &steering, &mut x);
    render_queue(QueueKind::FollowUp, &follow_up, &mut x);
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn draw_panel(page: &mut AgentPage, ctx: &mut Ctx, actions: &mut Vec<UiAction>) {
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.scrim);
    page.add_hit(bounds, AgentHit::PanelBackdrop);

    let sheet_h = bounds.height * 0.7;
    let sheet = make_rect(
        bounds.x,
        bounds.bottom() - sheet_h,
        bounds.right(),
        bounds.bottom(),
    );
    ctx.fill_round(sheet, ctx.theme.dims.radius_large, ctx.theme.colors.surface);
    ctx.stroke_round(
        sheet,
        ctx.theme.dims.radius_large,
        ctx.theme.colors.hairline,
        ctx.prefs.border_stroke_width_dp,
    );

    let mut y = sheet.y + ctx.spacing(3);
    let row_w = sheet.width - ctx.spacing(4) * 2.0;
    let x = sheet.x + ctx.spacing(2);

    let model_options = page.model_options().to_vec();
    let session_list = page.session_list().to_vec();
    let tool_list = page.tool_list().to_vec();
    let branches = page.branches().to_vec();
    let provider = page.provider().to_string();
    let model_id = page.model_id().to_string();

    match page.panel() {
        OpenPanel::ModelPicker => {
            panel_title(ctx, "选择模型", x, &mut y, row_w);
            if model_options.is_empty() {
                let current = format!("当前：{provider} / {model_id}");
                panel_row(ctx, &current, "", x, y, row_w, None, page);
                y += 48.0;
            }
            for (i, option) in model_options.iter().enumerate() {
                panel_row(
                    ctx,
                    &option.label,
                    &option.provider,
                    x,
                    y,
                    row_w,
                    Some(AgentHit::ModelOption(i)),
                    page,
                );
                y += 48.0;
            }
        }
        OpenPanel::ThinkingPicker => {
            panel_title(ctx, "思考等级", x, &mut y, row_w);
            for level in [
                ThinkingLevel::Off,
                ThinkingLevel::Low,
                ThinkingLevel::Medium,
                ThinkingLevel::High,
            ] {
                panel_row(
                    ctx,
                    thinking_label(level),
                    "",
                    x,
                    y,
                    row_w,
                    Some(AgentHit::ThinkingOption(level)),
                    page,
                );
                y += 48.0;
            }
        }
        OpenPanel::SessionDrawer => {
            panel_title(ctx, "历史会话", x, &mut y, row_w);
            panel_row(
                ctx,
                "新建会话",
                "",
                x,
                y,
                row_w,
                Some(AgentHit::NewSession),
                page,
            );
            y += 48.0;
            for (i, entry) in session_list.iter().enumerate() {
                let label = entry
                    .name
                    .clone()
                    .unwrap_or_else(|| entry.session_id.clone());
                let sub = entry.preview.clone().unwrap_or_else(|| entry.cwd.clone());
                panel_row(
                    ctx,
                    &label,
                    &sub,
                    x,
                    y,
                    row_w,
                    Some(AgentHit::SessionEntry(i)),
                    page,
                );
                y += 52.0;
            }
        }
        OpenPanel::ToolPanel => {
            panel_title(ctx, "工具", x, &mut y, row_w);
            for (i, tool) in tool_list.iter().enumerate() {
                panel_row(
                    ctx,
                    &tool.declaration.label,
                    &tool.declaration.name,
                    x,
                    y,
                    row_w,
                    Some(AgentHit::ToolToggle(i)),
                    page,
                );
                y += 48.0;
            }
        }
        OpenPanel::TreePanel => {
            panel_title(ctx, "会话分支", x, &mut y, row_w);
            for (i, branch) in branches.iter().enumerate() {
                panel_row(
                    ctx,
                    &branch.preview,
                    &branch.id,
                    x,
                    y,
                    row_w,
                    Some(AgentHit::TreeEntry(i)),
                    page,
                );
                y += 48.0;
            }
        }
        OpenPanel::Menu => {
            panel_title(ctx, "菜单", x, &mut y, row_w);
            panel_row(
                ctx,
                "新会话",
                "",
                x,
                y,
                row_w,
                Some(AgentHit::NewSession),
                page,
            );
            y += 48.0;
            panel_row(
                ctx,
                "压缩上下文",
                "",
                x,
                y,
                row_w,
                Some(AgentHit::Compact),
                page,
            );
            y += 48.0;
            panel_row(
                ctx,
                "重试 / 继续",
                "",
                x,
                y,
                row_w,
                Some(AgentHit::RetryContinue),
                page,
            );
        }
        OpenPanel::Settings => {
            panel_title(ctx, "模型设置", x, &mut y, row_w);
            let summary = page.settings_summary();
            let current = format!("当前：{} / {}", summary.provider, summary.model_id);
            panel_row(ctx, &current, "", x, y, row_w, None, page);
            y += 48.0;
            y = draw_provider_form(page, ctx, x, y, row_w);

            let save = make_rect(x, y, x + row_w, y + 44.0);
            ctx.fill_round(save, ctx.theme.dims.radius_medium, ctx.theme.colors.accent);
            let save_label = "保存并开始";
            let save_size = ctx.measure(save_label, &ctx.aux_style(), row_w, WrapMode::None);
            ctx.draw_text(
                save_label,
                save.center().x - save_size.width / 2.0,
                save.center().y - ctx.aux_style().font_size / 2.0,
                ctx.theme.colors.surface,
                &ctx.aux_style(),
                row_w,
                WrapMode::None,
            );
            page.add_hit(save, AgentHit::SetupSave);
            y += 56.0;

            let close = make_rect(x, y, x + row_w, y + 40.0);
            let close_label = "关闭";
            let close_size = ctx.measure(close_label, &ctx.aux_style(), row_w, WrapMode::None);
            ctx.draw_text(
                close_label,
                close.center().x - close_size.width / 2.0,
                close.center().y - ctx.aux_style().font_size / 2.0,
                ctx.theme.colors.text_secondary,
                &ctx.aux_style(),
                row_w,
                WrapMode::None,
            );
            page.add_hit(close, AgentHit::SettingsClose);
        }
        OpenPanel::Skills => {
            panel_title(ctx, "技能", x, &mut y, row_w);
            if let Some(detail) = page.skill_detail().map(str::to_string) {
                let back = make_rect(x, y, x + row_w, y + 36.0);
                let back_icon = make_rect(
                    back.x,
                    back.center().y - 10.0,
                    back.x + 20.0,
                    back.center().y + 10.0,
                );
                ctx.icon(Icon::Back, back_icon, ctx.theme.colors.text_secondary);
                ctx.draw_text(
                    &detail,
                    back.x + 28.0,
                    back.center().y - ctx.aux_style().font_size / 2.0,
                    ctx.theme.colors.text_primary,
                    &ctx.aux_style(),
                    row_w - 28.0,
                    WrapMode::None,
                );
                page.add_hit(back, AgentHit::SkillDetailBack);
                y += 40.0;

                let body = make_rect(x, y, x + row_w, sheet.bottom() - 16.0);
                ctx.push_clip(body);
                match page.skill_content() {
                    Some((_, text)) => {
                        ctx.draw_text(
                            text,
                            body.x + 4.0,
                            body.y,
                            ctx.theme.colors.text_primary,
                            &ctx.aux_style(),
                            body.width - 8.0,
                            WrapMode::Word,
                        );
                    }
                    None if page.skill_loading().is_some() => {
                        ctx.draw_text(
                            "加载中…",
                            body.x + 4.0,
                            body.y,
                            ctx.theme.colors.text_tertiary,
                            &ctx.aux_style(),
                            body.width - 8.0,
                            WrapMode::Word,
                        );
                    }
                    None => {
                        ctx.draw_text(
                            "暂无内容",
                            body.x + 4.0,
                            body.y,
                            ctx.theme.colors.text_tertiary,
                            &ctx.aux_style(),
                            body.width - 8.0,
                            WrapMode::Word,
                        );
                    }
                }
                ctx.pop_clip();
            } else {
                let list = page.skill_list().to_vec();
                if list.is_empty() {
                    panel_row(ctx, "暂无已加载技能", "", x, y, row_w, None, page);
                    y += 48.0;
                }
                for (i, skill) in list.iter().enumerate() {
                    panel_row(
                        ctx,
                        &skill.name,
                        &skill.description,
                        x,
                        y,
                        row_w,
                        Some(AgentHit::SkillEntry(i)),
                        page,
                    );
                    y += 52.0;
                }
            }
        }
        OpenPanel::None => {}
    }
    let _ = actions;
}

fn panel_title(ctx: &mut Ctx, title: &str, x: f32, y: &mut f32, row_w: f32) {
    ctx.draw_text(
        title,
        x,
        *y,
        ctx.theme.colors.text_primary,
        &ctx.title_style(),
        row_w,
        WrapMode::None,
    );
    *y += 40.0;
}

#[allow(clippy::too_many_arguments)]
fn panel_row(
    ctx: &mut Ctx,
    label: &str,
    sub: &str,
    x: f32,
    y: f32,
    row_w: f32,
    hit: Option<AgentHit>,
    page: &mut AgentPage,
) {
    let boxed = make_rect(x, y, x + row_w, y + 44.0);
    ctx.fill_round(
        boxed,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        label,
        boxed.x + 14.0,
        boxed.y + 8.0,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        row_w - 28.0,
        WrapMode::None,
    );
    if !sub.is_empty() {
        ctx.draw_text(
            sub,
            boxed.x + 14.0,
            boxed.y + 26.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row_w - 28.0,
            WrapMode::None,
        );
    }
    if let Some(hit) = hit {
        page.add_hit(boxed, hit);
    }
}

// ---------------------------------------------------------------------------
// Extension prompt dialog
// ---------------------------------------------------------------------------

fn draw_prompt(page: &mut AgentPage, ctx: &mut Ctx, actions: &mut Vec<UiAction>) {
    let Some(prompt) = page.prompt().cloned() else {
        return;
    };
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.scrim);

    let card_w = (bounds.width - 48.0).min(360.0);
    let card_h = 180.0 + prompt.options.len() as f32 * 48.0;
    let card = make_rect(
        bounds.center().x - card_w / 2.0,
        bounds.center().y - card_h / 2.0,
        bounds.center().x + card_w / 2.0,
        bounds.center().y + card_h / 2.0,
    );
    ctx.fill_round(card, ctx.theme.dims.radius_large, ctx.theme.colors.surface);
    ctx.stroke_round(
        card,
        ctx.theme.dims.radius_large,
        ctx.theme.colors.hairline,
        ctx.prefs.border_stroke_width_dp,
    );

    let mut y = card.y + ctx.spacing(3);
    ctx.draw_text(
        &prompt.title,
        card.x + 20.0,
        y,
        ctx.theme.colors.text_primary,
        &ctx.title_style(),
        card.width - 40.0,
        WrapMode::Word,
    );
    y += 44.0;

    for (i, option) in prompt.options.iter().enumerate() {
        let row = make_rect(card.x + 20.0, y, card.right() - 20.0, y + 40.0);
        ctx.fill_round(
            row,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.accent_soft,
        );
        ctx.draw_text(
            &option.label,
            row.x + 14.0,
            row.center().y - ctx.aux_style().font_size / 2.0,
            ctx.theme.colors.accent,
            &ctx.aux_style(),
            row.width - 28.0,
            WrapMode::None,
        );
        page.add_hit(row, AgentHit::PromptOption(i));
        y += 48.0;
    }

    let cancel = make_rect(card.x + 20.0, y, card.right() - 20.0, y + 36.0);
    ctx.draw_text(
        "取消",
        cancel.center().x - 16.0,
        cancel.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        32.0,
        WrapMode::None,
    );
    page.add_hit(cancel, AgentHit::PromptCancel);
    let _ = actions;
}

// ---------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------

fn draw_toasts(page: &AgentPage, ctx: &mut Ctx, bounds: Rect) {
    let mut y = bounds.bottom() - 90.0;
    for toast in page.toasts().iter().rev() {
        let alpha = toast.fade();
        let w = ctx
            .measure(
                &toast.text,
                &ctx.aux_style(),
                bounds.width - 64.0,
                WrapMode::Word,
            )
            .width
            + 28.0;
        let boxed = make_rect(
            bounds.center().x - w / 2.0,
            y,
            bounds.center().x + w / 2.0,
            y + 36.0,
        );
        ctx.fill_round(
            boxed,
            boxed.height / 2.0,
            ctx.theme.colors.surface_subtle.with_alpha(alpha),
        );
        ctx.draw_text(
            &toast.text,
            boxed.x + 14.0,
            boxed.center().y - ctx.aux_style().font_size / 2.0,
            ctx.theme.colors.text_secondary.with_alpha(alpha),
            &ctx.aux_style(),
            boxed.width - 28.0,
            WrapMode::Word,
        );
        y -= 44.0;
    }
}
