//! Browser self-drawn views: overview panel (tab cards + address + bookmarks),
//! fullscreen top bar (id 40) and fullscreen bottom bar (id 41).

use super::{BarHit, BrowserBarPage, BrowserHit, BrowserPanelPage};
use crate::render::make_rect;
use crate::render::Ctx;
use ui_core::{Icon, WrapMode};

/// Draw the overview panel.
pub fn draw_panel(page: &mut BrowserPanelPage, ctx: &mut Ctx) {
    page.clear_hits();
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.bg);

    let bookmarks = page.bookmarks().to_vec();
    let tabs = page.tabs().to_vec();

    let top_h = ctx.top_bar_height();
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + top_h);
    ctx.fill(bar, ctx.theme.colors.bg);
    ctx.hairline_h(bar.bottom(), ctx.theme.colors.hairline);

    let address = if page.address_text().is_empty() {
        "搜索或输入网址".to_string()
    } else {
        page.address_text().to_string()
    };
    let address_box = make_rect(
        bar.x + ctx.spacing(2),
        bar.center().y - 16.0,
        bar.right() - 76.0,
        bar.center().y + 16.0,
    );
    ctx.fill_round(
        address_box,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        &address,
        address_box.x + 14.0,
        address_box.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        address_box.width - 28.0,
        WrapMode::None,
    );
    page.add_hit(address_box, BrowserHit::NavigateAddress);

    let menu_box = make_rect(
        bar.right() - 40.0,
        bar.center().y - 18.0,
        bar.right() - 4.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::More, menu_box, ctx.theme.colors.text_primary);
    page.add_hit(menu_box, BrowserHit::Menu);

    let mut content_top = bar.bottom();
    if !bookmarks.is_empty() {
        let links = make_rect(bounds.x, content_top, bounds.right(), content_top + 36.0);
        let mut x = ctx.spacing(2);
        for (i, link) in bookmarks.iter().enumerate() {
            let w = ctx
                .measure(&link.label, &ctx.tiny_style(), 120.0, WrapMode::None)
                .width
                + 20.0;
            let chip = make_rect(
                x,
                links.center().y - 13.0,
                x + w.min(140.0),
                links.center().y + 13.0,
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
            page.add_hit(chip, BrowserHit::Bookmark(i));
            x = chip.right() + ctx.spacing(1);
        }
        content_top = links.bottom();
    }

    let bottom_h = 48.0;
    let list = make_rect(
        bounds.x,
        content_top,
        bounds.right(),
        bounds.bottom() - bottom_h,
    );
    ctx.canvas.push_clip(list);
    let mut y = list.y + ctx.spacing(2);
    for (i, tab) in tabs.iter().enumerate() {
        let card_h = 84.0;
        let card = make_rect(
            list.x + ctx.spacing(2),
            y,
            list.right() - ctx.spacing(2),
            y + card_h,
        );
        ctx.fill_round(card, ctx.theme.dims.radius_medium, ctx.theme.colors.surface);
        ctx.stroke_round(
            card,
            ctx.theme.dims.radius_medium,
            ctx.theme.colors.hairline,
            ctx.prefs.border_stroke_width_dp,
        );

        let thumb = make_rect(card.x + 12.0, card.y + 14.0, card.x + 96.0, card.y + 70.0);
        ctx.fill_round(
            thumb,
            ctx.theme.dims.radius_small,
            ctx.theme.colors.surface_subtle,
        );
        let letter = tab.title.chars().next().unwrap_or('·').to_string();
        ctx.draw_text(
            &letter,
            thumb.center().x - ctx.title_style().font_size / 2.0,
            thumb.center().y - ctx.title_style().font_size / 2.0,
            ctx.theme.colors.text_tertiary,
            &ctx.title_style(),
            32.0,
            WrapMode::None,
        );

        ctx.draw_text(
            &tab.title,
            thumb.right() + 12.0,
            card.y + 16.0,
            ctx.theme.colors.text_primary,
            &ctx.aux_style(),
            card.width - thumb.width - 60.0,
            WrapMode::None,
        );
        ctx.draw_text(
            &tab.url,
            thumb.right() + 12.0,
            card.y + 36.0,
            ctx.theme.colors.text_tertiary,
            &ctx.tiny_style(),
            card.width - thumb.width - 60.0,
            WrapMode::None,
        );
        if tab.agent_controlled {
            ctx.canvas.fill_circle(
                ui_core::Point::new(thumb.right() + 18.0, card.y + 58.0),
                4.0,
                &ui_core::Paint::solid(ctx.theme.colors.accent),
            );
            ctx.draw_text(
                "Agent",
                thumb.right() + 28.0,
                card.y + 52.0,
                ctx.theme.colors.accent,
                &ctx.tiny_style(),
                60.0,
                WrapMode::None,
            );
        }

        let close = make_rect(
            card.right() - 30.0,
            card.y + 10.0,
            card.right() - 8.0,
            card.y + 32.0,
        );
        ctx.icon(Icon::Close, close, ctx.theme.colors.text_tertiary);
        page.add_hit(close, BrowserHit::CloseTab(i));
        page.add_hit(card, BrowserHit::OpenTab(i));
        y += card_h + ctx.spacing(2);
    }
    ctx.canvas.pop_clip();

    if tabs.is_empty() {
        let hint = "暂无打开的标签页";
        let size = ctx.measure(hint, &ctx.aux_style(), list.width - 32.0, WrapMode::Word);
        ctx.draw_text(
            hint,
            list.center().x - size.width / 2.0,
            list.center().y,
            ctx.theme.colors.text_tertiary,
            &ctx.aux_style(),
            list.width - 32.0,
            WrapMode::Word,
        );
    }

    let bar_bottom = make_rect(
        bounds.x,
        bounds.bottom() - bottom_h,
        bounds.right(),
        bounds.bottom(),
    );
    ctx.fill(bar_bottom, ctx.theme.colors.surface_subtle);
    let new_box = make_rect(
        bar_bottom.x + ctx.spacing(2),
        bar_bottom.center().y - 18.0,
        bar_bottom.x + 44.0,
        bar_bottom.center().y + 18.0,
    );
    ctx.icon(Icon::Plus, new_box, ctx.theme.colors.text_primary);
    page.add_hit(new_box, BrowserHit::NewTab);

    let status = if page.process_alive {
        match page.memory_mb() {
            Some(mb) => format!("进程存活 · {mb} MB"),
            None => "进程存活".to_string(),
        }
    } else {
        "进程未启动".to_string()
    };
    ctx.draw_text(
        &status,
        bar_bottom.center().x - 80.0,
        bar_bottom.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_secondary,
        &ctx.aux_style(),
        160.0,
        WrapMode::None,
    );
    let mem_box = make_rect(
        bar_bottom.right() - 44.0,
        bar_bottom.center().y - 18.0,
        bar_bottom.right() - 8.0,
        bar_bottom.center().y + 18.0,
    );
    ctx.icon(Icon::Refresh, mem_box, ctx.theme.colors.text_primary);
    page.add_hit(mem_box, BrowserHit::ReleaseMemory);
}

/// Draw the fullscreen top bar (page id 40).
pub fn draw_top_bar(page: &mut BrowserBarPage, ctx: &mut Ctx) {
    page.clear_hits();
    let bounds = ctx.bounds;
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + 46.0);
    ctx.fill(bar, ctx.theme.colors.bg);
    ctx.hairline_h(bar.bottom(), ctx.theme.colors.hairline);

    let back_box = make_rect(
        bar.x + 4.0,
        bar.center().y - 18.0,
        bar.x + 40.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::Back, back_box, ctx.theme.colors.text_primary);
    page.add_hit(back_box, BarHit::Back);

    let secure_icon = if page.secure() {
        Icon::Link
    } else {
        Icon::AlertTriangle
    };
    let secure_box = make_rect(
        back_box.right() + 4.0,
        bar.center().y - 14.0,
        back_box.right() + 32.0,
        bar.center().y + 14.0,
    );
    ctx.icon(secure_icon, secure_box, ctx.theme.colors.text_secondary);

    let address_box = make_rect(
        secure_box.right() + 8.0,
        bar.center().y - 16.0,
        bar.right() - 84.0,
        bar.center().y + 16.0,
    );
    let label = if page.url().is_empty() {
        page.title()
    } else {
        page.url()
    };
    ctx.fill_round(
        address_box,
        ctx.theme.dims.radius_medium,
        ctx.theme.colors.surface_subtle,
    );
    ctx.draw_text(
        label,
        address_box.x + 14.0,
        address_box.center().y - ctx.aux_style().font_size / 2.0,
        ctx.theme.colors.text_primary,
        &ctx.aux_style(),
        address_box.width - 28.0,
        WrapMode::None,
    );

    let reload_box = make_rect(
        bar.right() - 76.0,
        bar.center().y - 18.0,
        bar.right() - 40.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::Refresh, reload_box, ctx.theme.colors.text_primary);
    page.add_hit(reload_box, BarHit::Reload);
    let close_box = make_rect(
        bar.right() - 36.0,
        bar.center().y - 18.0,
        bar.right() - 4.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::Close, close_box, ctx.theme.colors.text_primary);
    page.add_hit(close_box, BarHit::CloseTab);
}

/// Draw the fullscreen bottom bar (page id 41).
pub fn draw_bottom_bar(page: &mut BrowserBarPage, ctx: &mut Ctx) {
    page.clear_hits();
    let bounds = ctx.bounds;
    let bar = make_rect(
        bounds.x,
        bounds.bottom() - 44.0,
        bounds.right(),
        bounds.bottom(),
    );
    ctx.fill(bar, ctx.theme.colors.bg);
    ctx.hairline_h(bar.y, ctx.theme.colors.hairline);

    let slots = [
        (Icon::Back, BarHit::Back, page.can_back()),
        (Icon::Forward, BarHit::Forward, page.can_forward()),
        (Icon::PageBrowser, BarHit::OpenTabs, true),
        (Icon::Star, BarHit::Bookmarks, true),
        (Icon::More, BarHit::Menu, true),
    ];
    let slot_w = bar.width / slots.len() as f32;
    for (i, (icon, hit, enabled)) in slots.iter().enumerate() {
        let boxed = make_rect(
            bar.x + slot_w * i as f32,
            bar.center().y - 18.0,
            bar.x + slot_w * (i + 1) as f32,
            bar.center().y + 18.0,
        );
        let color = if *enabled {
            ctx.theme.colors.text_primary
        } else {
            ctx.theme.colors.text_tertiary
        };
        ctx.icon(*icon, boxed, color);
        page.add_hit(boxed, *hit);
    }
}
