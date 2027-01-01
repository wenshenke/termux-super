//! Self-drawn painters for the file-manager overlay subviews.
//!
//! Every painter receives the host-fed model already stored in the
//! [`super::FilesOverlay`] and registers hit regions for the current frame.

use super::editor::EditorFocus;
use super::hex::BYTES_PER_ROW;
use super::models::*;
use super::overlay::{EditorFocusProxy, FilesOverlayHit, FilesOverlayKind, RenameState};
use super::FilesPage;
use crate::action::{ConflictDecision, ToolchainOp, UiAction};
use crate::render::make_rect;
use crate::render::Ctx;
use ui_core::{Icon, Rect, WrapMode};

/// Draw the topmost overlay subview on top of the main surface.
pub fn draw_overlay(page: &mut FilesPage, ctx: &mut Ctx, actions: &mut Vec<UiAction>) {
    let Some(kind) = page.overlay().current().cloned() else {
        return;
    };
    match kind {
        FilesOverlayKind::Preview(info) => draw_preview(page, ctx, &info, actions),
        FilesOverlayKind::Editor(state) => draw_editor(page, ctx, state, actions),
        FilesOverlayKind::Hex(state) => draw_hex(page, ctx, state, actions),
        FilesOverlayKind::Archive(feed) => draw_archive(page, ctx, &feed, actions),
        FilesOverlayKind::ApkInfo(info) => draw_apk_info(page, ctx, &info, actions),
        FilesOverlayKind::Toolchain(tools) => draw_toolchain(page, ctx, &tools, actions),
        FilesOverlayKind::Apps(apps) => draw_apps(page, ctx, &apps, actions),
        FilesOverlayKind::Jadx(feed) => draw_jadx(page, ctx, &feed, actions),
        FilesOverlayKind::Tasks(tasks) => draw_tasks(page, ctx, &tasks, actions),
        FilesOverlayKind::Conflict(info) => draw_conflict(page, ctx, &info, actions),
        FilesOverlayKind::Trash(entries) => draw_trash(page, ctx, &entries, actions),
        FilesOverlayKind::Rename(state) => draw_rename(page, ctx, state, actions),
        FilesOverlayKind::Channel(info) => draw_channel(page, ctx, &info, actions),
    }
}

// ---- Shared frame helpers ----------------------------------------------------

fn draw_top_bar(page: &mut FilesPage, ctx: &mut Ctx, title: &str) -> f32 {
    let bounds = ctx.bounds;
    let top_h = ctx.top_bar_height();
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + top_h);
    ctx.fill(bar, ctx.theme.colors.surface);
    let back = make_rect(bounds.x, bar.y, bounds.x + 44.0, bar.bottom());
    ctx.icon(Icon::Back, back, ctx.theme.colors.text_primary);
    page.add_overlay_hit(back, FilesOverlayHit::Back);
    ctx.draw_text(
        title,
        back.right(),
        bar.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        bounds.width - back.right() - 16.0,
        WrapMode::None,
    );
    ctx.hairline_h(bar.bottom(), ctx.theme.colors.hairline);
    bar.bottom()
}

fn body_rect(bounds: Rect, top: f32, bottom: f32) -> Rect {
    make_rect(bounds.x, top, bounds.right(), bounds.bottom() - bottom)
}

/// A rounded label chip.
fn draw_chip(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    rect: Rect,
    label: &str,
    hit: FilesOverlayHit,
    active: bool,
) {
    let bg = if active {
        ctx.theme.colors.accent_soft
    } else {
        ctx.theme.colors.surface_subtle
    };
    ctx.fill_round(rect, ctx.theme.dims.radius_small, bg);
    let color = if active {
        ctx.theme.colors.accent
    } else {
        ctx.theme.colors.text_secondary
    };
    ctx.draw_text(
        label,
        rect.x + 10.0,
        rect.center().y - ctx.tiny_style().font_size / 2.0,
        color,
        &ctx.tiny_style(),
        rect.width - 20.0,
        WrapMode::None,
    );
    page.add_overlay_hit(rect, hit);
}

/// A bottom action button labeled `label`.
fn draw_action(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    rect: Rect,
    label: &str,
    hit: FilesOverlayHit,
    danger: bool,
) {
    ctx.fill_round(
        rect,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    let color = if danger {
        ctx.theme.colors.danger
    } else {
        ctx.theme.colors.text_primary
    };
    ctx.draw_text(
        label,
        rect.x + 12.0,
        rect.center().y - ctx.aux_style().font_size / 2.0,
        color,
        &ctx.aux_style(),
        rect.width - 24.0,
        WrapMode::None,
    );
    page.add_overlay_hit(rect, hit);
}

/// Generic two-column key/value row.
fn draw_kv(ctx: &mut Ctx, x: f32, y: f32, width: f32, key: &str, value: &str) -> f32 {
    ctx.draw_text(
        key,
        x,
        y,
        ctx.theme.colors.text_tertiary,
        &ctx.tiny_style(),
        96.0,
        WrapMode::None,
    );
    ctx.draw_text(
        value,
        x + 104.0,
        y,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        width - 104.0,
        WrapMode::None,
    );
    y + 22.0
}

// ---- 1. File preview ---------------------------------------------------------

fn draw_preview(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    info: &PreviewInfo,
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, &info.name);
    let bounds = ctx.bounds;
    let bottom_h = 56.0;
    let body = body_rect(bounds, top, bottom_h);
    ctx.push_clip(body);

    let meta = format!(
        "{} · {}",
        crate::details::format_bytes(info.size),
        if info.encoding.is_empty() {
            "未知编码".to_string()
        } else {
            info.encoding.clone()
        }
    );
    let mut y = body.y + ctx.spacing(2);
    ctx.draw_text(
        &meta,
        body.x + ctx.spacing(2),
        y,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        body.width - 32.0,
        WrapMode::None,
    );
    y += 24.0;

    if let Some(image) = &info.image_meta {
        let boxed = make_rect(
            body.x + ctx.spacing(2),
            y,
            body.right() - ctx.spacing(2),
            y + 160.0,
        );
        ctx.fill_round(
            boxed,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.surface_subtle,
        );
        ctx.icon(
            Icon::Image,
            make_rect(
                boxed.center().x - 24.0,
                boxed.center().y - 24.0,
                boxed.center().x + 24.0,
                boxed.center().y + 24.0,
            ),
            ctx.theme.colors.text_tertiary,
        );
        let label = format!("{} × {} · {}", image.width, image.height, image.mime);
        ctx.draw_text(
            &label,
            boxed.x,
            boxed.bottom() - 24.0,
            ctx.theme.colors.text_secondary,
            &ctx.tiny_style(),
            boxed.width,
            WrapMode::None,
        );
        y = boxed.bottom() + ctx.spacing(2);
    }

    if !info.lines.is_empty() {
        let line_h = 19.0;
        for line in &info.lines {
            let row = make_rect(
                body.x + ctx.spacing(2),
                y,
                body.right() - ctx.spacing(2),
                y + line_h,
            );
            ctx.draw_text(
                line,
                row.x,
                row.y,
                ctx.theme.colors.text_primary,
                &ctx.code_style(),
                row.width,
                WrapMode::None,
            );
            y += line_h;
            if y > body.bottom() - line_h {
                break;
            }
        }
    } else if info.image_meta.is_none() {
        let hint = "无法预览此文件";
        let size = ctx.measure(hint, &ctx.aux_style(), body.width - 32.0, WrapMode::Word);
        ctx.draw_text(
            hint,
            body.center().x - size.width / 2.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            body.width - 32.0,
            WrapMode::Word,
        );
    }

    if info.truncated {
        let note = "内容过长，已截断";
        ctx.draw_text(
            note,
            body.x + ctx.spacing(2),
            body.bottom() - 20.0,
            ctx.theme.colors.warning,
            &ctx.tiny_style(),
            body.width - 32.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 4.0) / 4.0;
    let mut x = bar.x + gap;
    let buttons = [
        ("编辑器", FilesOverlayHit::OpenInEditor),
        ("HEX", FilesOverlayHit::OpenInHex),
        ("交给 Agent", FilesOverlayHit::HandToAgent),
        ("分享", FilesOverlayHit::Share),
    ];
    for (label, hit) in buttons {
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 10.0, x + btn_w, bar.bottom() - 10.0),
            label,
            hit,
            false,
        );
        x += btn_w + gap;
    }
    let _ = actions;
}

// ---- 2. Text editor ----------------------------------------------------------

fn draw_editor(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    mut state: super::editor::EditorState,
    actions: &mut Vec<UiAction>,
) {
    let _ = actions;
    let top = draw_top_bar(page, ctx, &state.feed.path);
    let bounds = ctx.bounds;
    let bottom_h = 88.0;
    let body = body_rect(bounds, top, bottom_h);

    // Status strip.
    let status_h = 28.0;
    let status = make_rect(body.x, body.y, body.right(), body.y + status_h);
    let caret = format!("{}:{}", state.caret_line(), state.caret_col());
    let modified = if state.modified() {
        " · 已修改"
    } else {
        ""
    };
    let status_text = format!(
        "{} · {} · {} {}",
        state.encoding, state.newline, caret, modified
    );
    ctx.draw_text(
        &status_text,
        status.x + 12.0,
        status.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        status.width - 24.0,
        WrapMode::None,
    );

    let code_top = status.bottom();
    let code_bottom = body.bottom();
    let text = state.text().to_string();
    let lines: Vec<&str> = text.lines().collect();
    let line_h = 20.0;
    let visible = ((code_bottom - code_top) / line_h).floor() as usize;
    let content_h = lines.len() as f32 * line_h;
    state.scroll.viewport = code_bottom - code_top;
    state.scroll.content = content_h;
    let offset = state.scroll.offset;

    let code = make_rect(body.x, code_top, body.right(), code_bottom);
    ctx.push_clip(code);
    let caret_line = state.caret_line().saturating_sub(1);
    let mut y = code_top - offset;
    let number_w = 44.0;
    for (i, line) in lines.iter().enumerate().take(visible + 2) {
        if y + line_h < code_top {
            y += line_h;
            continue;
        }
        if y > code_bottom {
            break;
        }
        let row = make_rect(code.x, y, code.right(), y + line_h);
        if i == caret_line {
            ctx.fill(row, ctx.theme.colors.accent_soft);
        }
        ctx.draw_text(
            &format!("{:}", i + 1),
            row.x + 8.0,
            row.y + 3.0,
            ctx.theme.colors.text_tertiary,
            &ctx.code_style(),
            number_w,
            WrapMode::None,
        );
        ctx.draw_text(
            line,
            row.x + number_w,
            row.y + 3.0,
            ctx.theme.colors.text_primary,
            &ctx.code_style(),
            row.width - number_w - 12.0,
            WrapMode::None,
        );
        y += line_h;
    }
    ctx.pop_clip();

    // Find / replace row when an auxiliary field owns focus.
    // Find / replace / goto row.
    draw_editor_aux_inputs(page, ctx, &state, body);

    // Auxiliary editing bar.
    let aux_bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom() - 44.0,
    );
    let symbols = ["Tab", "←", "→", "Home", "End", "{", "}", "(", ")", ";", "="];
    let mut x = aux_bar.x + 8.0;
    let chip_w = 56.0;
    for label in symbols {
        let hit = match label {
            "Tab" => FilesOverlayHit::EditorTab,
            "←" => FilesOverlayHit::EditorLeft,
            "→" => FilesOverlayHit::EditorRight,
            "Home" => FilesOverlayHit::EditorHome,
            "End" => FilesOverlayHit::EditorEnd,
            other => FilesOverlayHit::EditorInsertSymbol(other.to_string()),
        };
        draw_chip(
            page,
            ctx,
            make_rect(x, aux_bar.y + 8.0, x + chip_w - 6.0, aux_bar.bottom() - 8.0),
            label,
            hit,
            false,
        );
        x += chip_w;
        if x > aux_bar.right() - chip_w {
            break;
        }
    }

    // Bottom: undo / redo / search / save.
    let bar = make_rect(
        bounds.x,
        bounds.bottom() - 44.0,
        bounds.right(),
        bounds.bottom(),
    );
    let buttons = [
        ("撤销", FilesOverlayHit::EditorUndo),
        ("重做", FilesOverlayHit::EditorRedo),
        ("查找", FilesOverlayHit::EditorFind),
        ("保存", FilesOverlayHit::EditorSave),
        ("另存为", FilesOverlayHit::EditorSaveAs),
    ];
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * (buttons.len() + 1) as f32) / buttons.len() as f32;
    let mut x = bar.x + gap;
    for (label, hit) in buttons {
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 8.0, x + btn_w, bar.bottom() - 8.0),
            label,
            hit,
            false,
        );
        x += btn_w + gap;
    }
}

fn draw_editor_aux_inputs(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    state: &super::editor::EditorState,
    body: Rect,
) {
    let row = make_rect(body.x, body.bottom() - 32.0, body.right(), body.bottom());
    let chip_w = (row.width - 24.0) / 3.0;
    let entries = [
        (
            EditorFocusProxy::Find,
            EditorFocus::Find,
            format!("查找: {}", state.find.text()),
        ),
        (
            EditorFocusProxy::Replace,
            EditorFocus::Replace,
            format!("替换: {}", state.replace.text()),
        ),
        (
            EditorFocusProxy::Goto,
            EditorFocus::Goto,
            format!("行号: {}", state.goto.text()),
        ),
    ];
    let mut x = row.x;
    for (proxy, focus, label) in entries {
        let chip = make_rect(x, row.y, x + chip_w - 8.0, row.bottom());
        draw_chip(
            page,
            ctx,
            chip,
            &label,
            FilesOverlayHit::EditorFocusField(proxy),
            state.focus == focus,
        );
        x += chip_w;
    }
}

// ---- 3. HEX editor -----------------------------------------------------------

fn draw_hex(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    state: super::hex::HexState,
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, &state.feed.path);
    let bounds = ctx.bounds;
    let bottom_h = 60.0;
    let body = body_rect(bounds, top, bottom_h);

    let total = if state.feed.total_size > 0 {
        state.feed.total_size
    } else {
        state.working.len() as u64
    };
    let status = format!(
        "偏移 0x{:X} / 共 {} 字节 · {}",
        state.feed.offset,
        total,
        if state.modified() {
            "已修改"
        } else {
            "未修改"
        }
    );
    ctx.draw_text(
        &status,
        body.x + 12.0,
        body.y + 4.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        body.width - 24.0,
        WrapMode::None,
    );

    let row_h = 22.0;
    let offset_w = 72.0;
    let hex_w = 180.0;
    let ascii_x = body.x + offset_w + hex_w + 12.0;
    let mut y = body.y + 26.0;

    let rows = state.working.len().div_ceil(BYTES_PER_ROW);
    for row in 0..rows {
        let row_rect = make_rect(body.x, y, body.right(), y + row_h);
        let base = row * BYTES_PER_ROW;
        ctx.draw_text(
            &format!("0x{:08X}", state.feed.offset + base as u64),
            row_rect.x + 8.0,
            row_rect.y + 3.0,
            ctx.theme.colors.text_secondary,
            &ctx.code_style(),
            offset_w,
            WrapMode::None,
        );
        let mut hex_parts = String::new();
        let mut ascii = String::new();
        for j in 0..BYTES_PER_ROW {
            let idx = base + j;
            let Some(byte) = state.working.get(idx) else {
                hex_parts.push_str("   ");
                ascii.push(' ');
                continue;
            };
            let hex = format!("{:02X} ", byte);
            hex_parts.push_str(&hex);
            ascii.push(if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            });
        }
        let selected_row = state
            .selected
            .is_some_and(|i| (base..base + BYTES_PER_ROW).contains(&i));
        if selected_row {
            ctx.fill(row_rect, ctx.theme.colors.accent_soft);
        }
        ctx.draw_text(
            &hex_parts,
            row_rect.x + offset_w,
            row_rect.y + 3.0,
            ctx.theme.colors.text_primary,
            &ctx.code_style(),
            hex_w,
            WrapMode::None,
        );
        ctx.draw_text(
            &ascii,
            ascii_x,
            row_rect.y + 3.0,
            ctx.theme.colors.text_secondary,
            &ctx.code_style(),
            body.right() - ascii_x - 8.0,
            WrapMode::None,
        );
        // Hit region per byte cell (roughly one cell per byte group).
        for j in 0..BYTES_PER_ROW {
            let idx = base + j;
            if idx >= state.working.len() {
                break;
            }
            let cell_w = hex_w / BYTES_PER_ROW as f32;
            let cell = make_rect(
                row_rect.x + offset_w + j as f32 * cell_w,
                row_rect.y,
                row_rect.x + offset_w + (j + 1) as f32 * cell_w,
                row_rect.bottom(),
            );
            page.add_overlay_hit(cell, FilesOverlayHit::HexCell { index: idx });
        }
        y += row_h;
    }

    if state.is_empty() {
        let hint = "暂无数据";
        ctx.draw_text(
            hint,
            body.center().x - 30.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 3.0) / 3.0;
    let mut x = bar.x + gap;
    let buttons = [
        ("保存", FilesOverlayHit::HexSave),
        ("另存为", FilesOverlayHit::HexSaveAs),
        ("请求下一段", FilesOverlayHit::HexNext),
    ];
    for (label, hit) in buttons {
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 10.0, x + btn_w, bar.bottom() - 10.0),
            label,
            hit,
            false,
        );
        x += btn_w + gap;
    }
    let _ = actions;
}

// ---- 4. Archive browser ------------------------------------------------------

fn draw_archive(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    feed: &ArchiveFeed,
    actions: &mut Vec<UiAction>,
) {
    let title = feed
        .dir_stack
        .last()
        .cloned()
        .unwrap_or_else(|| feed.archive.clone());
    let top = draw_top_bar(page, ctx, &title);
    let bounds = ctx.bounds;
    let bottom_h = 56.0;
    let body = body_rect(bounds, top, bottom_h);

    let crumb = if feed.dir_stack.is_empty() {
        "包根目录".to_string()
    } else {
        feed.dir_stack.join(" / ")
    };
    ctx.draw_text(
        &crumb,
        body.x + 12.0,
        body.y + 6.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        body.width - 24.0,
        WrapMode::None,
    );

    let row_h = 52.0;
    let mut y = body.y + 28.0;
    for (i, entry) in feed.entries.iter().enumerate() {
        let row = make_rect(body.x, y, body.right(), y + row_h);
        let icon = if entry.is_dir {
            Icon::Folder
        } else {
            Icon::Archive
        };
        ctx.icon(
            icon,
            make_rect(
                row.x + 12.0,
                row.center().y - 14.0,
                row.x + 40.0,
                row.center().y + 14.0,
            ),
            ctx.theme.colors.text_secondary,
        );
        ctx.draw_text(
            &entry.name,
            row.x + 48.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 120.0,
            WrapMode::None,
        );
        let size = format!(
            "{} / 压缩 {}",
            crate::details::format_bytes(entry.size),
            crate::details::format_bytes(entry.compressed)
        );
        let mut subtitle = size;
        if entry.encrypted {
            subtitle.push_str(" · 加密");
        }
        ctx.draw_text(
            &subtitle,
            row.x + 48.0,
            row.y + 28.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row.width - 120.0,
            WrapMode::None,
        );
        page.add_overlay_hit(row, FilesOverlayHit::ArchiveEntryOpen { index: i });
        y += row_h;
    }

    if feed.entries.is_empty() {
        ctx.draw_text(
            "空目录",
            body.center().x - 30.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 3.0) / 3.0;
    let mut x = bar.x + gap;
    let buttons = [
        ("返回上级", FilesOverlayHit::ArchiveBack),
        ("解压选中", FilesOverlayHit::ArchiveExtract),
        ("解压到当前目录", FilesOverlayHit::ArchiveExtractHere),
    ];
    for (label, hit) in buttons {
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 10.0, x + btn_w, bar.bottom() - 10.0),
            label,
            hit,
            false,
        );
        x += btn_w + gap;
    }
    let _ = actions;
}

// ---- 5. APK info -------------------------------------------------------------

fn draw_apk_info(page: &mut FilesPage, ctx: &mut Ctx, info: &ApkInfo, actions: &mut Vec<UiAction>) {
    let top = draw_top_bar(page, ctx, "APK 信息");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;
    let w = body.width;
    y = draw_kv(ctx, body.x, y, w, "包名", &info.package);
    y = draw_kv(
        ctx,
        body.x,
        y,
        w,
        "版本",
        &format!("{} ({})", info.version_name, info.version_code),
    );
    y = draw_kv(
        ctx,
        body.x,
        y,
        w,
        "SDK",
        &format!("min {} / target {}", info.min_sdk, info.target_sdk),
    );
    y = draw_kv(
        ctx,
        body.x,
        y,
        w,
        "大小",
        &crate::details::format_bytes(info.size),
    );
    y = draw_kv(ctx, body.x, y, w, "ABI", &info.abis.join(", "));
    y = draw_kv(ctx, body.x, y, w, "签名", &info.signatures.join(" · "));

    y += 10.0;
    ctx.draw_text(
        "权限",
        body.x,
        y,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        w - 24.0,
        WrapMode::None,
    );
    y += 22.0;
    for perm in &info.permissions {
        ctx.draw_text(
            &format!("· {perm}"),
            body.x + 12.0,
            y,
            ctx.theme.colors.text_primary,
            &ctx.tiny_style(),
            w - 24.0,
            WrapMode::None,
        );
        y += 18.0;
    }
    y += 8.0;
    ctx.draw_text(
        "组件",
        body.x,
        y,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        w - 24.0,
        WrapMode::None,
    );
    y += 22.0;
    for comp in &info.components {
        ctx.draw_text(
            &format!("· {comp}"),
            body.x + 12.0,
            y,
            ctx.theme.colors.text_primary,
            &ctx.tiny_style(),
            w - 24.0,
            WrapMode::None,
        );
        y += 18.0;
    }
    ctx.pop_clip();
    let _ = actions;
}

// ---- 6. Toolchain workbench ---------------------------------------------------

fn draw_toolchain(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    tools: &[ToolchainTool],
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "工具箱");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;

    for (i, tool) in tools.iter().enumerate() {
        let row = make_rect(body.x, y, body.right(), y + 56.0);
        ctx.fill_round(
            row,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.surface_subtle,
        );
        ctx.draw_text(
            &tool.name,
            row.x + 12.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 120.0,
            WrapMode::None,
        );
        let status = if tool.installed {
            format!("就绪 · {}", tool.version)
        } else {
            "未安装".to_string()
        };
        ctx.draw_text(
            &status,
            row.x + 12.0,
            row.y + 28.0,
            if tool.installed {
                ctx.theme.colors.success
            } else {
                ctx.theme.colors.text_tertiary
            },
            &ctx.tiny_style(),
            row.width - 120.0,
            WrapMode::None,
        );
        if !tool.installed {
            let btn = make_rect(
                row.right() - 96.0,
                row.center().y - 14.0,
                row.right() - 12.0,
                row.center().y + 14.0,
            );
            draw_action(
                page,
                ctx,
                btn,
                "安装",
                FilesOverlayHit::ToolInstall { index: i },
                false,
            );
        }
        y += 64.0;
    }

    y += 8.0;
    ctx.draw_text(
        "APK 操作",
        body.x,
        y,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        body.width - 24.0,
        WrapMode::None,
    );
    y += 22.0;
    let ops: [(ToolchainOp, &str); 7] = [
        (ToolchainOp::DecompileJadx, "反编译查看 (JADX)"),
        (ToolchainOp::ApktoolUnpack, "Apktool 解包"),
        (ToolchainOp::Rebuild, "回编译"),
        (ToolchainOp::Sign, "签名"),
        (ToolchainOp::CloneApp, "共存克隆"),
        (ToolchainOp::ExtractApk, "提取安装包"),
        (ToolchainOp::ViewTree, "查看源码树"),
    ];
    let grid_w = (body.width - 24.0) / 2.0;
    for (j, (op, label)) in ops.iter().enumerate() {
        let col = j % 2;
        let row_pos = j / 2;
        let bx = body.x + col as f32 * (grid_w + 8.0);
        let by = y + row_pos as f32 * 44.0;
        let btn = make_rect(bx, by, bx + grid_w, by + 38.0);
        draw_action(
            page,
            ctx,
            btn,
            label,
            FilesOverlayHit::ToolRun { op: *op },
            false,
        );
    }
    ctx.pop_clip();
    let _ = actions;
}

// ---- 7. Installed apps --------------------------------------------------------

fn draw_apps(page: &mut FilesPage, ctx: &mut Ctx, apps: &[AppEntry], actions: &mut Vec<UiAction>) {
    let top = draw_top_bar(page, ctx, "已安装应用");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;
    for (i, app) in apps.iter().enumerate() {
        let row = make_rect(body.x, y, body.right(), y + 56.0);
        ctx.icon(
            Icon::Apk,
            make_rect(
                row.x + 12.0,
                row.center().y - 14.0,
                row.x + 40.0,
                row.center().y + 14.0,
            ),
            ctx.theme.colors.text_secondary,
        );
        ctx.draw_text(
            &app.label,
            row.x + 48.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 160.0,
            WrapMode::None,
        );
        let sub = format!(
            "{} · {} · {}{}",
            app.package,
            app.version,
            crate::details::format_bytes(app.size),
            if app.is_system { " · 系统" } else { "" }
        );
        ctx.draw_text(
            &sub,
            row.x + 48.0,
            row.y + 28.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row.width - 160.0,
            WrapMode::None,
        );
        let btn = make_rect(
            row.right() - 96.0,
            row.center().y - 14.0,
            row.right() - 12.0,
            row.center().y + 14.0,
        );
        page.add_overlay_hit(row, FilesOverlayHit::AppOpen { index: i });
        draw_action(
            page,
            ctx,
            btn,
            "提取 APK",
            FilesOverlayHit::AppExtract { index: i },
            false,
        );
        y += 64.0;
    }
    if apps.is_empty() {
        ctx.draw_text(
            "无应用",
            body.center().x - 30.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();
    let _ = actions;
}

// ---- 8. JADX source tree -------------------------------------------------------

fn draw_jadx(page: &mut FilesPage, ctx: &mut Ctx, feed: &JadxFeed, actions: &mut Vec<UiAction>) {
    let top = draw_top_bar(page, ctx, "源码浏览");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);

    let tree_h = body.height * 0.4;
    let tree = make_rect(body.x, body.y, body.right(), body.y + tree_h);
    let mut y = tree.y + 8.0;
    for (i, node) in feed.root.iter().enumerate() {
        let row = make_rect(tree.x + 12.0, y, tree.right() - 12.0, y + 26.0);
        let icon = if node.is_dir {
            Icon::Folder
        } else {
            Icon::Code
        };
        ctx.icon(
            icon,
            make_rect(
                row.x,
                row.center().y - 10.0,
                row.x + 20.0,
                row.center().y + 10.0,
            ),
            ctx.theme.colors.text_secondary,
        );
        ctx.draw_text(
            &node.name,
            row.x + 28.0,
            row.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_primary,
            &ctx.tiny_style(),
            row.width - 40.0,
            WrapMode::None,
        );
        let hit = if node.is_dir {
            FilesOverlayHit::JadxToggle { index: i }
        } else {
            FilesOverlayHit::JadxFileOpen { index: i }
        };
        page.add_overlay_hit(row, hit);
        y += 26.0;
    }

    let content = make_rect(body.x, tree.bottom(), body.right(), body.bottom());
    if let Some(file) = &feed.open_file {
        let top_row = make_rect(content.x, content.y, content.right(), content.y + 30.0);
        ctx.draw_text(
            &file.name,
            top_row.x + 12.0,
            top_row.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_secondary,
            &ctx.tiny_style(),
            content.width - 120.0,
            WrapMode::None,
        );
        let copy_btn = make_rect(
            top_row.right() - 80.0,
            top_row.center().y - 12.0,
            top_row.right() - 12.0,
            top_row.center().y + 12.0,
        );
        draw_action(
            page,
            ctx,
            copy_btn,
            "复制",
            FilesOverlayHit::JadxCopy,
            false,
        );
        let mut cy = top_row.bottom() + 8.0;
        for line in file.content.lines().take(40) {
            ctx.draw_text(
                line,
                content.x + 12.0,
                cy,
                ctx.theme.colors.text_primary,
                &ctx.code_style(),
                content.width - 24.0,
                WrapMode::None,
            );
            cy += 18.0;
        }
    } else {
        ctx.draw_text(
            "选择左侧文件查看源码",
            content.center().x - 60.0,
            content.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            160.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();
    let _ = actions;
}

// ---- 9. Task center ------------------------------------------------------------

fn status_label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Running => "进行中",
        TaskStatus::Paused => "已暂停",
        TaskStatus::Done => "已完成",
        TaskStatus::Failed => "失败",
        TaskStatus::Cancelled => "已取消",
    }
}

fn draw_tasks(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    tasks: &[TaskView],
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "任务中心");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;

    for task in tasks {
        let row = make_rect(body.x, y, body.right(), y + 84.0);
        ctx.fill_round(
            row,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.surface_subtle,
        );
        ctx.draw_text(
            &task.name,
            row.x + 12.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 160.0,
            WrapMode::None,
        );
        let badge = status_label(task.status);
        ctx.draw_text(
            badge,
            row.right() - 80.0,
            row.y + 10.0,
            match task.status {
                TaskStatus::Done => ctx.theme.colors.success,
                TaskStatus::Failed | TaskStatus::Cancelled => ctx.theme.colors.danger,
                _ => ctx.theme.colors.accent,
            },
            &ctx.tiny_style(),
            72.0,
            WrapMode::None,
        );

        // Progress bar.
        let bar = make_rect(row.x + 12.0, row.y + 34.0, row.right() - 12.0, row.y + 42.0);
        ctx.fill_round(bar, 4.0, ctx.theme.colors.surface);
        let filled = make_rect(
            bar.x,
            bar.y,
            bar.width * task.progress.clamp(0.0, 1.0),
            bar.bottom(),
        );
        ctx.fill_round(filled, 4.0, ctx.theme.colors.accent);

        let meta = format!(
            "{} · {} MB/s · 已用 {}s · 剩余 {}s",
            task.current_file,
            task.speed_mbps,
            task.elapsed_ms / 1000,
            task.remaining_ms / 1000
        );
        ctx.draw_text(
            &meta,
            row.x + 12.0,
            row.y + 50.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row.width - 24.0,
            WrapMode::None,
        );

        // Controls.
        let mut x = row.x + 12.0;
        let controls: Vec<(FilesOverlayHit, &str)> = match task.status {
            TaskStatus::Running => vec![
                (
                    FilesOverlayHit::TaskPause {
                        id: task.id.clone(),
                    },
                    "暂停",
                ),
                (
                    FilesOverlayHit::TaskCancel {
                        id: task.id.clone(),
                    },
                    "取消",
                ),
                (
                    FilesOverlayHit::TaskDetails {
                        id: task.id.clone(),
                    },
                    "详情",
                ),
            ],
            TaskStatus::Paused => vec![
                (
                    FilesOverlayHit::TaskResume {
                        id: task.id.clone(),
                    },
                    "继续",
                ),
                (
                    FilesOverlayHit::TaskCancel {
                        id: task.id.clone(),
                    },
                    "取消",
                ),
                (
                    FilesOverlayHit::TaskDetails {
                        id: task.id.clone(),
                    },
                    "详情",
                ),
            ],
            TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled => vec![(
                FilesOverlayHit::TaskDetails {
                    id: task.id.clone(),
                },
                "详情",
            )],
        };
        for (hit, label) in controls {
            let btn = make_rect(x, row.bottom() - 26.0, x + 64.0, row.bottom() - 6.0);
            draw_action(page, ctx, btn, label, hit, false);
            x += 72.0;
        }
        y += 92.0;
    }

    if tasks.is_empty() {
        ctx.draw_text(
            "暂无任务",
            body.center().x - 30.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();

    // Clear-done action lives in the top-right slot.
    let clear = make_rect(
        bounds.right() - 100.0,
        top + 6.0,
        bounds.right() - 12.0,
        top + 36.0,
    );
    draw_action(
        page,
        ctx,
        clear,
        "清除已完成",
        FilesOverlayHit::TaskClearDone,
        false,
    );
    let _ = actions;
}

// ---- 10. Conflict panel --------------------------------------------------------

fn draw_conflict_card(
    ctx: &mut Ctx,
    x: f32,
    y: f32,
    width: f32,
    title: &str,
    name: &str,
    size: u64,
) {
    let rect = make_rect(x, y, x + width, y + 100.0);
    ctx.fill_round(
        rect,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        title,
        rect.x + 12.0,
        rect.y + 10.0,
        ctx.theme.colors.text_tertiary,
        &ctx.tiny_style(),
        rect.width - 24.0,
        WrapMode::None,
    );
    ctx.draw_text(
        name,
        rect.x + 12.0,
        rect.y + 32.0,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        rect.width - 24.0,
        WrapMode::None,
    );
    ctx.draw_text(
        &crate::details::format_bytes(size),
        rect.x + 12.0,
        rect.y + 56.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        rect.width - 24.0,
        WrapMode::None,
    );
}

fn draw_conflict(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    info: &ConflictInfo,
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "冲突处理");
    let bounds = ctx.bounds;
    let bottom_h = 120.0;
    let body = body_rect(bounds, top, bottom_h);
    ctx.push_clip(body);

    let half = (body.width - 24.0) / 2.0;
    draw_conflict_card(
        ctx,
        body.x,
        body.y + 12.0,
        half,
        "源文件",
        &info.source_name,
        info.source_size,
    );
    draw_conflict_card(
        ctx,
        body.x + half + 8.0,
        body.y + 12.0,
        half,
        "目标已存在",
        &info.target_name,
        info.target_size,
    );

    // Apply-to-all checkbox.
    let check = make_rect(
        body.x + 12.0,
        body.bottom() - 30.0,
        body.x + 30.0,
        body.bottom() - 12.0,
    );
    if info.apply_to_all {
        ctx.fill_round(check, ctx.theme.dims.radius_small, ctx.theme.colors.accent);
        ctx.icon(Icon::CheckCircle, check, ctx.theme.colors.surface);
    } else {
        ctx.stroke_round(
            check,
            ctx.theme.dims.radius_small,
            ctx.theme.colors.hairline,
            1.0,
        );
    }
    page.add_overlay_hit(check, FilesOverlayHit::ConflictApplyAll);
    ctx.draw_text(
        "应用到剩余全部",
        check.right() + 8.0,
        check.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        160.0,
        WrapMode::None,
    );
    ctx.pop_clip();

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let decisions = [
        (ConflictDecision::Skip, "跳过"),
        (ConflictDecision::Overwrite, "覆盖"),
        (ConflictDecision::KeepBoth, "保留两者"),
        (ConflictDecision::Compare, "对比"),
    ];
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 5.0) / 4.0;
    let mut x = bar.x + gap;
    for (decision, label) in decisions {
        let hit = FilesOverlayHit::ConflictDecision(decision);
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 12.0, x + btn_w, bar.bottom() - 12.0),
            label,
            hit,
            false,
        );
        x += btn_w + gap;
    }
    let _ = actions;
}

// ---- 11. Trash -----------------------------------------------------------------

fn draw_trash(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    entries: &[TrashEntry],
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "回收站");
    let bounds = ctx.bounds;
    let bottom_h = 56.0;
    let body = body_rect(bounds, top, bottom_h);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;
    for (i, entry) in entries.iter().enumerate() {
        let row = make_rect(body.x, y, body.right(), y + 56.0);
        ctx.icon(
            Icon::Trash,
            make_rect(
                row.x + 12.0,
                row.center().y - 14.0,
                row.x + 40.0,
                row.center().y + 14.0,
            ),
            ctx.theme.colors.text_secondary,
        );
        ctx.draw_text(
            &entry.name,
            row.x + 48.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 140.0,
            WrapMode::None,
        );
        let sub = format!(
            "{} · {} · 删除于 {}",
            entry.original_path,
            crate::details::format_bytes(entry.size),
            entry.deleted_at
        );
        ctx.draw_text(
            &sub,
            row.x + 48.0,
            row.y + 28.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row.width - 140.0,
            WrapMode::None,
        );
        page.add_overlay_hit(row, FilesOverlayHit::TrashEntryToggle { index: i });
        y += 64.0;
    }
    if entries.is_empty() {
        ctx.draw_text(
            "回收站为空",
            body.center().x - 40.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 4.0) / 3.0;
    let mut x = bar.x + gap;
    let buttons = [
        ("还原", FilesOverlayHit::TrashRestore),
        ("永久删除", FilesOverlayHit::TrashPermanent),
        ("清空回收站", FilesOverlayHit::TrashEmpty),
    ];
    for (label, hit) in buttons {
        let danger = matches!(
            hit,
            FilesOverlayHit::TrashEmpty | FilesOverlayHit::TrashPermanent
        );
        draw_action(
            page,
            ctx,
            make_rect(x, bar.y + 10.0, x + btn_w, bar.bottom() - 10.0),
            label,
            hit,
            danger,
        );
        x += btn_w + gap;
    }
    let _ = actions;
}

// ---- 12. Batch rename ----------------------------------------------------------

fn draw_rename(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    state: RenameState,
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "批量重命名");
    let bounds = ctx.bounds;
    let bottom_h = 56.0;
    let body = body_rect(bounds, top, bottom_h);
    ctx.push_clip(body);
    let mut y = body.y + 12.0;

    let find_hit = FilesOverlayHit::RenameFocus(RenameField::Find);
    let repl_hit = FilesOverlayHit::RenameFocus(RenameField::Replacement);
    let seq_hit = FilesOverlayHit::RenameFocus(RenameField::Sequence);
    let row = make_rect(body.x, y, body.right(), 40.0);
    draw_chip(
        page,
        ctx,
        row,
        &format!("查找: {}", state.find.text()),
        find_hit,
        state.focus == RenameField::Find,
    );
    y += 48.0;
    let row = make_rect(body.x, y, body.right(), 40.0);
    draw_chip(
        page,
        ctx,
        row,
        &format!("替换: {}", state.replacement.text()),
        repl_hit,
        state.focus == RenameField::Replacement,
    );
    y += 48.0;
    let row = make_rect(body.x, y, body.right(), 40.0);
    draw_chip(
        page,
        ctx,
        row,
        &format!("序号模板: {}", state.sequence.text()),
        seq_hit,
        state.focus == RenameField::Sequence,
    );
    y += 48.0;

    // Toggles.
    let toggle_regex = make_rect(body.x, y, 140.0, 32.0);
    draw_chip(
        page,
        ctx,
        toggle_regex,
        "正则表达式",
        FilesOverlayHit::RenameToggleRegex,
        state.rule.regex,
    );
    let cases = [
        (CaseRule::Keep, "保持大小写"),
        (CaseRule::Lower, "小写"),
        (CaseRule::Upper, "大写"),
        (CaseRule::Capitalize, "首字母大写"),
    ];
    let mut x = toggle_regex.right() + 8.0;
    for (case, label) in cases {
        let chip = make_rect(x, y, 96.0, 32.0);
        draw_chip(
            page,
            ctx,
            chip,
            label,
            FilesOverlayHit::RenameCase(case),
            state.rule.case == case,
        );
        x += 104.0;
    }
    y += 44.0;

    // Preview table.
    for preview in &state.previews {
        let row = make_rect(body.x, y, body.right(), 32.0);
        let color = if preview.conflict {
            ctx.theme.colors.danger
        } else {
            ctx.theme.colors.text_primary
        };
        ctx.draw_text(
            &preview.original,
            row.x + 12.0,
            row.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.text_secondary,
            &ctx.tiny_style(),
            row.width / 2.0 - 12.0,
            WrapMode::None,
        );
        ctx.draw_text(
            &preview.proposed,
            row.x + row.width / 2.0,
            row.center().y - ctx.tiny_style().font_size / 2.0,
            color,
            &ctx.tiny_style(),
            row.width / 2.0 - 12.0,
            WrapMode::None,
        );
        y += 32.0;
    }
    if state.previews.is_empty() {
        ctx.draw_text(
            "无预览",
            body.center().x - 30.0,
            body.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            120.0,
            WrapMode::None,
        );
    }
    ctx.pop_clip();

    let bar = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    let gap = ctx.spacing(2);
    let btn_w = (bar.width - gap * 3.0) / 2.0;
    draw_action(
        page,
        ctx,
        make_rect(
            bar.x + gap,
            bar.y + 10.0,
            bar.x + gap + btn_w,
            bar.bottom() - 10.0,
        ),
        "取消",
        FilesOverlayHit::RenameCancel,
        false,
    );
    draw_action(
        page,
        ctx,
        make_rect(
            bar.x + 2.0 * gap + btn_w,
            bar.y + 10.0,
            bar.right() - gap,
            bar.bottom() - 10.0,
        ),
        "执行",
        FilesOverlayHit::RenameExecute,
        false,
    );
    let _ = actions;
}

// ---- 13. Channel guide ----------------------------------------------------------

fn draw_channel(
    page: &mut FilesPage,
    ctx: &mut Ctx,
    info: &ChannelInfo,
    actions: &mut Vec<UiAction>,
) {
    let top = draw_top_bar(page, ctx, "权限通道");
    let bounds = ctx.bounds;
    let body = body_rect(bounds, top, 16.0);
    ctx.push_clip(body);

    let channel_label = match info.channel {
        ChannelKind::Normal => "普通 shell",
        ChannelKind::Root => "Root su",
        ChannelKind::Shizuku => "Shizuku rish",
    };
    let probe_label = match info.probe {
        ChannelProbe::Unknown => "探测中",
        ChannelProbe::Available => "可用",
        ChannelProbe::Unavailable => "不可用",
        ChannelProbe::Restricted => "受限",
    };
    let status_color = match info.probe {
        ChannelProbe::Available => ctx.theme.colors.success,
        ChannelProbe::Unavailable | ChannelProbe::Restricted => ctx.theme.colors.warning,
        ChannelProbe::Unknown => ctx.theme.colors.text_tertiary,
    };

    let card = make_rect(body.x, body.y + 12.0, body.right(), 120.0);
    ctx.fill_round(
        card,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        &format!("当前通道：{channel_label}"),
        card.x + 12.0,
        card.y + 12.0,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        card.width - 24.0,
        WrapMode::None,
    );
    ctx.draw_text(
        &format!("状态：{probe_label}"),
        card.x + 12.0,
        card.y + 38.0,
        status_color,
        &ctx.aux_style(),
        card.width - 24.0,
        WrapMode::None,
    );
    ctx.draw_text(
        &info.guide,
        card.x + 12.0,
        card.y + 64.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        card.width - 24.0,
        WrapMode::Word,
    );

    let retry = make_rect(card.x, card.bottom() + 12.0, card.right(), 40.0);
    draw_action(
        page,
        ctx,
        retry,
        "重试",
        FilesOverlayHit::ChannelRetry,
        false,
    );
    ctx.pop_clip();
    let _ = actions;
}
