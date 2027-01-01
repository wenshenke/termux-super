//! Terminal chrome self-drawn view: session tab strip and extra-keys bar over
//! the native terminal surface. The middle rectangle is reported back to the
//! shell as a native embed area.

use super::{TerminalChromePage, TerminalHit, EXTRA_KEYS};
use crate::render::make_rect;
use crate::render::Ctx;
use ui_core::{Icon, Rect};

/// Draw the terminal chrome. `native_rects` receives the viewport where the
/// host embeds the original `TerminalView`.
pub fn draw_page(page: &mut TerminalChromePage, ctx: &mut Ctx, native_rects: &mut Vec<Rect>) {
    page.clear_hits();
    let bounds = ctx.bounds;
    ctx.fill(bounds, ctx.theme.colors.bg);

    let top_h = ctx.top_bar_height();
    let bar = make_rect(bounds.x, bounds.y, bounds.right(), bounds.y + top_h);
    ctx.fill(bar, ctx.theme.colors.bg);
    ctx.hairline_h(bar.bottom(), ctx.theme.colors.hairline);

    let sessions = page.sessions().to_vec();
    let mut x = ctx.spacing(2);
    for (i, session) in sessions.iter().enumerate() {
        let tab_w = 128.0;
        let tab = make_rect(x, bar.center().y - 15.0, x + tab_w, bar.center().y + 15.0);
        let active = page.active() == i;
        let bg = if active {
            ctx.theme.colors.accent_soft
        } else {
            ctx.theme.colors.surface_subtle
        };
        ctx.fill_round(tab, ctx.theme.dims.radius_small, bg);
        let title_color = if active {
            ctx.theme.colors.accent
        } else {
            ctx.theme.colors.text_primary
        };
        ctx.draw_text(
            &session.title,
            tab.x + 10.0,
            tab.y + 5.0,
            title_color,
            &ctx.aux_style(),
            tab_w - 20.0,
            ui_core::WrapMode::None,
        );
        if !session.process.is_empty() {
            ctx.draw_text(
                &session.process,
                tab.x + 10.0,
                tab.y + 21.0,
                ctx.theme.colors.text_tertiary,
                &ctx.tiny_style(),
                tab_w - 20.0,
                ui_core::WrapMode::None,
            );
        }
        page.add_hit(tab, TerminalHit::Switch(i));
        x = tab.right() + ctx.spacing(1);
    }

    let new_box = make_rect(
        bar.right() - 76.0,
        bar.center().y - 18.0,
        bar.right() - 38.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::Plus, new_box, ctx.theme.colors.text_primary);
    page.add_hit(new_box, TerminalHit::New);

    let menu_box = make_rect(
        bar.right() - 36.0,
        bar.center().y - 18.0,
        bar.right() - 4.0,
        bar.center().y + 18.0,
    );
    ctx.icon(Icon::More, menu_box, ctx.theme.colors.text_primary);
    page.add_hit(menu_box, TerminalHit::Menu);

    let mut keys_bottom = bounds.bottom();
    if page.extra_keys_enabled() {
        let row_h = 36.0;
        let gap = 8.0;
        let strip_h = row_h * 2.0 + gap * 3.0;
        let strip = make_rect(
            bounds.x,
            bar.bottom(),
            bounds.right(),
            bar.bottom() + strip_h,
        );
        ctx.fill(strip, ctx.theme.colors.surface_subtle);

        let per_row = EXTRA_KEYS.len().div_ceil(2);
        for (row, chunk) in EXTRA_KEYS.chunks(per_row).enumerate() {
            let row_y = strip.y + gap + row as f32 * (row_h + gap);
            let mut kx = ctx.spacing(2);
            for label in chunk {
                let key_w = 64.0;
                let key = make_rect(kx, row_y, kx + key_w, row_y + row_h);
                ctx.fill_round(key, ctx.theme.dims.radius_small, ctx.theme.colors.surface);
                ctx.draw_text(
                    label,
                    key.center().x - 18.0,
                    key.center().y - ctx.aux_style().font_size / 2.0,
                    ctx.theme.colors.text_primary,
                    &ctx.aux_style(),
                    36.0,
                    ui_core::WrapMode::None,
                );
                page.add_hit(key, TerminalHit::ExtraKey((*label).to_string()));
                kx = key.right() + ctx.spacing(1);
            }
        }
        keys_bottom = strip.bottom();
    }

    let native_top = if page.extra_keys_enabled() {
        keys_bottom
    } else {
        bar.bottom()
    };
    native_rects.push(make_rect(
        bounds.x,
        native_top,
        bounds.right(),
        bounds.bottom(),
    ));
}
