package com.termux.shell.pages;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.view.MotionEvent;
import android.view.View;

import com.termux.shell.core.Theme;
import com.termux.shell.core.Tokens;
import com.termux.shell.core.ViaDraw;
import com.termux.shell.core.icons.Icons;
import com.termux.shell.shell.ScreenHostControl;

/**
 * 第 3 屏文件管理器占位视图（M0）：顶栏（四宫格入口 + 静态面包屑 `$HOME`）+ 空态标记。
 * 真实文件列表与双栏操作属 M3，本屏不实现。
 */
public class FilesPageView extends View {

    private final ScreenHostControl control;
    private final Theme theme;

    private final Paint bgPaint;
    private final Paint textSecondaryPaint;
    private final Paint textTertiaryPaint;
    private final Paint iconPaint;
    private final Paint hairlinePaint;

    private final RectF gridHit = new RectF();

    public FilesPageView(Context context, ScreenHostControl control) {
        super(context);
        this.control = control;
        this.theme = Theme.of(context);

        bgPaint = ViaDraw.fillPaint(theme.bg);
        textSecondaryPaint = ViaDraw.textPaint(theme.textSecondary, Tokens.FONT_BODY_SP, false, context);
        textTertiaryPaint = ViaDraw.textPaint(theme.textTertiary, Tokens.FONT_META_SP, false, context);
        iconPaint = ViaDraw.strokePaint(theme.textSecondary, Tokens.ICON_STROKE_DP, context);
        hairlinePaint = ViaDraw.fillPaint(theme.hairline);

        setContentDescription("screen=files");
    }

    @Override
    protected void onDraw(Canvas canvas) {
        float density = getResources().getDisplayMetrics().density;
        float width = getWidth();
        float height = getHeight();
        float topbar = Tokens.TOPBAR_HEIGHT_DP * density;
        float padTop = getPaddingTop();
        float padBottom = getPaddingBottom();

        canvas.drawRect(0, 0, width, height, bgPaint);

        drawTopBar(canvas, width, topbar, density, padTop);
        drawEmptyState(canvas, width, height, topbar, density, padTop, padBottom);
    }

    private void drawTopBar(Canvas canvas, float width, float topbar, float density, float padTop) {
        float target = Tokens.TOUCH_TARGET_DP * density;
        float cy = padTop + topbar / 2f;

        gridHit.set(0, padTop, target, padTop + topbar);
        ViaDraw.drawIcon(canvas, Icons.grid(), target / 2f, cy, 24 * density, iconPaint);

        String breadcrumb = "$HOME";
        ViaDraw.drawText(canvas, breadcrumb, target + Tokens.SPACING_12 * density,
                cy - (textSecondaryPaint.ascent() + textSecondaryPaint.descent()) / 2f,
                Paint.Align.LEFT, textSecondaryPaint);

        canvas.drawRect(0, padTop + topbar - density, width, padTop + topbar, hairlinePaint);
    }

    private void drawEmptyState(Canvas canvas, float width, float height, float topbar, float density,
                                float padTop, float padBottom) {
        float contentTop = padTop + topbar;
        float contentBottom = height - padBottom;
        float centerY = contentTop + (contentBottom - contentTop) / 2f - Tokens.SPACING_16 * density;
        ViaDraw.drawIcon(canvas, Icons.files(), width / 2f, centerY, 40 * density, iconPaint);
        ViaDraw.drawText(canvas, "文件列表", width / 2f, centerY + Tokens.SPACING_24 * density,
                Paint.Align.CENTER, textTertiaryPaint);
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        // 消费 DOWN 以成为触摸目标；横向拖拽由 FourScreenHost 通过 onInterceptTouchEvent 接管。
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                return true;
            case MotionEvent.ACTION_UP:
                if (gridHit.contains(event.getX(), event.getY())) {
                    control.openSwitcher();
                }
                return true;
            default:
                return true;
        }
    }
}
