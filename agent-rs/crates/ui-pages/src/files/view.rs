//! File manager self-drawn view: breadcrumb strip, quick links, dual/single
//! panes, entry rows, the multi-select action bar, the dual-pane divider and
//! the heavy overlay subviews.

use super::{FileEntry, FileKind, FilesHit, FilesPage};
use crate::files::overlay_view;
use crate::render::make_rect;
use crate::render::Ctx;
use ui_core::{Icon, Rect, WrapMode};

/// Draw the file manager surface.
pub fn draw_page(page: &mut FilesPage, ctx: &mut Ctx) {
    page.clear_hits();
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.bg);

    if page.overlay_open() {
        overlay_view::draw_overlay(page, ctx, &mut Vec::new());
        return;
    }

    let top_h = ctx.top_bar_height();
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + top_h);
    ctx.fill(bar, ctx.theme.colors.bg);
    draw_breadcrumb(page, ctx, bar);
    draw_top_actions(page, ctx, &bar);

    let mut content_top = bar.bottom();
    if !page.quick_links().is_empty() {
        let links = make_rect(bounds.x, content_top, bounds.right(), content_top + 36.0);
        draw_quick_links(page, ctx, &links);
        content_top = links.bottom();
    }

    let bottom_h = if page.multi_select() { 56.0 } else { 0.0 };
    let content = make_rect(
        bounds.x,
        content_top,
        bounds.right(),
        bounds.bottom() - bottom_h,
    );

    if page.dual_pane() {
        let gap = 12.0;
        let usable = content.width - gap;
        let a_w = usable * page.split_ratio();
        let left = make_rect(content.x, content.y, content.x + a_w, content.bottom());
        let divider = make_rect(
            left.right(),
            content.y,
            left.right() + gap,
            content.bottom(),
        );
        let right = make_rect(
            divider.right(),
            content.y,
            content.right(),
            content.bottom(),
        );
        page.register_divider(divider);
        draw_pane(page, ctx, 0, left);
        draw_divider(page, ctx, divider);
        draw_pane(page, ctx, 1, right);
    } else {
        draw_pane(page, ctx, 0, content);
    }

    if page.multi_select() {
        let bar = make_rect(
            bounds.x,
            bounds.bottom() - bottom_h,
            bounds.right(),
            bounds.bottom(),
        );
        draw_action_bar(page, ctx, &bar);
    }
}

fn draw_breadcrumb(page: &mut FilesPage, ctx: &mut Ctx, bar: Rect) {
    let pane = page.pane(page.active_pane()).cloned();
    let segments: Vec<String> = pane.map(|p| p.path).unwrap_or_default();
    let mut x = ctx.spacing(2);
    for (i, segment) in segments.iter().enumerate() {
        let w = ctx
            .measure(segment, &ctx.aux_style(), 120.0, WrapMode::None)
            .width
            + 20.0;
        let chip = make_rect(
            x,
            bar.center().y - 14.0,
            x + w.min(140.0),
            bar.center().y + 14.0,
        );
        ctx.fill_round(
            chip,
            ctx.theme.dims.radius_small,
            ctx.theme.colors.surface_subtle,
        );
        ctx.draw_text(
            segment,
            chip.x + 10.0,
            chip.center().y - ctx.aux_style().font_size / 2.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            chip.width - 20.0,
            WrapMode::None,
        );
        page.add_hit(chip, FilesHit::Breadcrumb(i));
        x = chip.right() + ctx.spacing(1);
    }
}

fn draw_top_actions(page: &mut FilesPage, ctx: &mut Ctx, bar: &Rect) {
    let mut x = bar.right() - ctx.spacing(2) - 36.0;
    let actions = [
        (Icon::Search, FilesHit::Search),
        (Icon::Folder, FilesHit::NewFolder),
        (Icon::More, FilesHit::TogglePane),
    ];
    for (icon, hit) in actions {
        let boxed = make_rect(x, bar.center().y - 18.0, x + 36.0, bar.center().y + 18.0);
        ctx.icon(icon, boxed, ctx.theme.colors.text_primary);
        page.add_hit(boxed, hit);
        x -= 40.0;
    }
}

fn draw_quick_links(page: &mut FilesPage, ctx: &mut Ctx, rect: &Rect) {
    let links = page.quick_links().to_vec();
    let mut x = ctx.spacing(2);
    for (i, link) in links.iter().enumerate() {
        let w = ctx
            .measure(&link.label, &ctx.tiny_style(), 120.0, WrapMode::None)
            .width
            + 20.0;
        let chip = make_rect(
            x,
            rect.center().y - 13.0,
            x + w.min(140.0),
            rect.center().y + 13.0,
        );
        ctx.fill_round(chip, chip.height / 2.0, ctx.theme.colors.accent_soft);
        ctx.draw_text(
            &link.label,
            chip.x + 10.0,
            chip.center().y - ctx.tiny_style().font_size / 2.0,
            ctx.theme.colors.accent,
            &ctx.tiny_style(),
            chip.width - 20.0,
            WrapMode::None,
        );
        page.add_hit(chip, FilesHit::QuickLink(i));
        x = chip.right() + ctx.spacing(1);
    }
}

/// The central divider handle between the two panes.
fn draw_divider(page: &mut FilesPage, ctx: &mut Ctx, rect: Rect) {
    let line = make_rect(
        rect.center().x - 1.0,
        rect.y + 12.0,
        rect.center().x + 1.0,
        rect.bottom() - 12.0,
    );
    ctx.fill(line, ctx.theme.colors.hairline);
    let grip = make_rect(
        rect.center().x - 8.0,
        rect.center().y - 16.0,
        rect.center().x + 8.0,
        rect.center().y + 16.0,
    );
    ctx.fill_round(
        grip,
        ctx.theme.dims.radius_small,
        ctx.theme.colors.surface_subtle,
    );
    let _ = page;
}

fn draw_pane(page: &mut FilesPage, ctx: &mut Ctx, pane_index: usize, rect: Rect) {
    ctx.fill(rect, ctx.theme.colors.bg);
    ctx.push_clip(rect);

    let pane = page.pane(pane_index).cloned();
    let entries: Vec<FileEntry> = pane.as_ref().map(|p| p.entries.clone()).unwrap_or_default();
    let selected: std::collections::HashSet<usize> = pane
        .as_ref()
        .map(|p| p.selected.clone())
        .unwrap_or_default();
    let diffs = page.diff_indices(pane_index).cloned().unwrap_or_default();

    let header_h = 30.0;
    let row_h = 52.0;
    let content_h = header_h + entries.len() as f32 * row_h;
    let offset = page.scroll_metrics(pane_index, rect.height, content_h);

    let header = make_rect(rect.x, rect.y, rect.right(), rect.y + header_h);
    let path = pane.as_ref().map(|p| p.path_string()).unwrap_or_default();
    ctx.draw_text(
        &path,
        header.x + 12.0,
        header.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.tiny_style(),
        rect.width - 24.0,
        WrapMode::None,
    );
    let count_label = format!("{} 项", entries.len());
    ctx.draw_text(
        &count_label,
        header.right() - 60.0,
        header.center().y - ctx.tiny_style().font_size / 2.0,
        ctx.theme.colors.text_tertiary,
        &ctx.tiny_style(),
        52.0,
        WrapMode::None,
    );

    let mut y = header.bottom() - offset;
    for (i, entry) in entries.iter().enumerate() {
        let row = make_rect(rect.x, y, rect.right(), y + row_h);
        if selected.contains(&i) {
            ctx.fill_round(
                row,
                ctx.theme.dims.radius_medium,
                ctx.theme.colors.accent_soft,
            );
        } else if diffs.contains(&i) {
            ctx.fill_round(
                row,
                ctx.theme.dims.radius_medium,
                ctx.theme.colors.diff_del_bg,
            );
        }
        let icon = entry_icon(entry.kind);
        let icon_box = make_rect(
            row.x + 12.0,
            row.center().y - 14.0,
            row.x + 40.0,
            row.center().y + 14.0,
        );
        ctx.icon(icon, icon_box, ctx.theme.colors.text_secondary);

        ctx.draw_text(
            &entry.name,
            icon_box.right() + 10.0,
            row.y + 10.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            row.width - 120.0,
            WrapMode::None,
        );
        let subtitle = format_subtitle(entry);
        ctx.draw_text(
            &subtitle,
            icon_box.right() + 10.0,
            row.y + 28.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            row.width - 120.0,
            WrapMode::None,
        );

        page.add_hit(
            row,
            FilesHit::EntryOpen {
                pane: pane_index,
                index: i,
            },
        );
        if page.multi_select() {
            let check = make_rect(
                row.right() - 36.0,
                row.center().y - 11.0,
                row.right() - 14.0,
                row.center().y + 11.0,
            );
            if selected.contains(&i) {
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
            page.add_hit(
                check,
                FilesHit::EntryToggleSelect {
                    pane: pane_index,
                    index: i,
                },
            );
        }
        y += row_h;
    }

    if entries.is_empty() {
        let hint = "空目录";
        let size = ctx.measure(hint, &ctx.aux_style(), rect.width - 32.0, WrapMode::Word);
        ctx.draw_text(
            hint,
            rect.center().x - size.width / 2.0,
            rect.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            rect.width - 32.0,
            WrapMode::Word,
        );
    }
    ctx.pop_clip();
}

fn draw_action_bar(page: &mut FilesPage, ctx: &mut Ctx, bar: &Rect) {
    ctx.fill(*bar, ctx.theme.colors.surface_subtle);
    let count: usize = page.panes().iter().map(|p| p.selection_len()).sum();
    let label = format!("已选 {count} 项");
    ctx.draw_text(
        &label,
        bar.x + 16.0,
        bar.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        120.0,
        WrapMode::None,
    );

    let actions = [
        (Icon::Copy, FilesHit::CopyToOpposite),
        (Icon::Cut, FilesHit::MoveToOpposite),
        (Icon::Trash, FilesHit::Delete),
        (Icon::Archive, FilesHit::Compress),
        (Icon::Share, FilesHit::Share),
        (Icon::Doc, FilesHit::Properties),
        (Icon::Send, FilesHit::HandToAgent),
    ];
    let mut x = bar.right() - ctx.spacing(2) - 36.0;
    for (icon, hit) in actions {
        let boxed = make_rect(x, bar.center().y - 18.0, x + 36.0, bar.center().y + 18.0);
        ctx.icon(icon, boxed, ctx.theme.colors.text_primary);
        page.add_hit(boxed, hit);
        x -= 44.0;
    }
}

fn entry_icon(kind: FileKind) -> Icon {
    match kind {
        FileKind::Folder => Icon::Folder,
        FileKind::Code => Icon::Code,
        FileKind::Archive => Icon::Archive,
        FileKind::Apk => Icon::Apk,
        FileKind::Image => Icon::Image,
        FileKind::Doc => Icon::Doc,
        FileKind::Database => Icon::Database,
        FileKind::Terminal => Icon::Terminal,
        FileKind::Link => Icon::Link,
        FileKind::Audio | FileKind::Video | FileKind::Executable | FileKind::Other => Icon::Doc,
    }
}

fn format_subtitle(entry: &FileEntry) -> String {
    let mut parts = Vec::new();
    if entry.kind == FileKind::Folder {
        parts.push("目录".to_string());
    } else if entry.size > 0 {
        parts.push(crate::details::format_bytes(entry.size));
    }
    if !entry.perms.is_empty() {
        parts.push(entry.perms.clone());
    }
    if entry.is_link {
        parts.push("链接".to_string());
    }
    parts.join(" · ")
}
