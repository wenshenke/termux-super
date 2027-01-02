package com.termux.shell.pages;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.view.MotionEvent;
import android.view.View;

import com.termux.shell.ShellHost;
import com.termux.shell.core.Theme;
import com.termux.shell.core.Tokens;
import com.termux.shell.core.ViaDraw;
import com.termux.shell.core.icons.Icons;
import com.termux.shell.shell.ScreenHostControl;

/**
 * 第 1 屏 Agent 占位视图（M0）：顶栏（四宫格入口 / 会话名胶囊 / 模型胶囊）+ 空态标记 + 底部输入胶囊。
 * 环境状态由 {@link ShellHost} 静态状态驱动，状态变化时自动重绘；不接 IME、无消息流。
 */
public class AgentPageView extends View {

    private final ScreenHostControl control;
    private final Theme theme;

    private final Paint bgPaint;
    private final Paint surfacePaint;
    private final Paint chipPaint;
    private final Paint chipStrokePaint;
    private final Paint textSecondaryPaint;
    private final Paint textTertiaryPaint;
    private final Paint iconPaint;
    private final Paint sendPaint;
    private final Paint hairlinePaint;

    private final RectF gridHit = new RectF();
    private final RectF inputCapsule = new RectF();
    private final RectF sendHit = new RectF();

    private boolean lastReady;

    public AgentPageView(Context context, ScreenHostControl control) {
        super(context);
        this.control = control;
        this.theme = Theme.of(context);

        bgPaint = ViaDraw.fillPaint(theme.bg);
        surfacePaint = ViaDraw.fillPaint(theme.surface);
        chipPaint = ViaDraw.fillPaint(theme.surfaceSubtle);
        chipStrokePaint = ViaDraw.strokePaint(theme.hairline, Tokens.HAIRLINE_DP, context);
        textSecondaryPaint = ViaDraw.textPaint(theme.textSecondary, Tokens.FONT_META_SP, false, context);
        textTertiaryPaint = ViaDraw.textPaint(theme.textTertiary, Tokens.FONT_META_SP, false, context);
        iconPaint = ViaDraw.strokePaint(theme.textSecondary, Tokens.ICON_STROKE_DP, context);
        sendPaint = ViaDraw.strokePaint(theme.accent, Tokens.ICON_STROKE_DP, context);
        hairlinePaint = ViaDraw.fillPaint(theme.hairline);

        setContentDescription("screen=agent");
        lastReady = ShellHost.isEnvironmentReady();
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        refreshEnvironmentState();
    }

    private void refreshEnvironmentState() {
        boolean ready = ShellHost.isEnvironmentReady();
        if (ready != lastReady) {
            lastReady = ready;
            invalidate();
        }
    }

    @Override
    protected void onDraw(Canvas canvas) {
        refreshEnvironmentState();

        float density = getResources().getDisplayMetrics().density;
        float width = getWidth();
        float height = getHeight();
        float topbar = Tokens.TOPBAR_HEIGHT_DP * density;
        float padTop = getPaddingTop();
        float padBottom = getPaddingBottom();

        canvas.drawRect(0, 0, width, height, bgPaint);

        drawTopBar(canvas, width, topbar, density, padTop);
        drawEmptyState(canvas, width, height, topbar, density, padTop, padBottom);
        drawInputCapsule(canvas, width, height, density, padBottom);
    }

    private void drawTopBar(Canvas canvas, float width, float topbar, float density, float padTop) {
        float target = Tokens.TOUCH_TARGET_DP * density;
        float cy = padTop + topbar / 2f;

        // 左侧四宫格入口热区
        gridHit.set(0, padTop, target, padTop + topbar);
        ViaDraw.drawIcon(canvas, Icons.grid(), target / 2f, cy, 24 * density, iconPaint);

        // 中间会话名胶囊
        String sessionName = "新会话";
        float chipH = 28 * density;
        float chipW = ViaDraw.measureText(textSecondaryPaint, sessionName) + 2 * Tokens.SPACING_12 * density;
        RectF sessionChip = new RectF(width / 2f - chipW / 2f, cy - chipH / 2f, width / 2f + chipW / 2f, cy + chipH / 2f);
        ViaDraw.fillRoundRect(canvas, sessionChip, Tokens.RADIUS_LARGE, getContext(), chipPaint);
        ViaDraw.strokeRoundRect(canvas, sessionChip, Tokens.RADIUS_LARGE, getContext(), chipStrokePaint);
        ViaDraw.drawText(canvas, sessionName, sessionChip.centerX(), baseline(sessionChip, textSecondaryPaint),
                Paint.Align.CENTER, textSecondaryPaint);

        // 右侧模型胶囊
        String modelName = "未配置模型";
        float modelW = ViaDraw.measureText(textSecondaryPaint, modelName) + 2 * Tokens.SPACING_12 * density;
        RectF modelChip = new RectF(width - Tokens.SPACING_16 * density - modelW, cy - chipH / 2f,
                width - Tokens.SPACING_16 * density, cy + chipH / 2f);
        ViaDraw.fillRoundRect(canvas, modelChip, Tokens.RADIUS_LARGE, getContext(), chipPaint);
        ViaDraw.strokeRoundRect(canvas, modelChip, Tokens.RADIUS_LARGE, getContext(), chipStrokePaint);
        ViaDraw.drawText(canvas, modelName, modelChip.centerX(), baseline(modelChip, textSecondaryPaint),
                Paint.Align.CENTER, textSecondaryPaint);

        // 顶栏发丝线
        canvas.drawRect(0, padTop + topbar - density, width, padTop + topbar, hairlinePaint);
    }

    private void drawEmptyState(Canvas canvas, float width, float height, float topbar, float density,
                                float padTop, float padBottom) {
        float contentTop = padTop + topbar;
        float contentBottom = height - padBottom;
        float centerY = contentTop + (contentBottom - contentTop) / 2f - Tokens.SPACING_16 * density;
        ViaDraw.drawIcon(canvas, Icons.agent(), width / 2f, centerY, 40 * density, iconPaint);

        String hint = ShellHost.environmentStatusText();
        ViaDraw.drawText(canvas, hint, width / 2f, centerY + Tokens.SPACING_24 * density,
                Paint.Align.CENTER, textTertiaryPaint);
    }

    private void drawInputCapsule(Canvas canvas, float width, float height, float density, float padBottom) {
        float capsuleH = Tokens.TOOLBAR_HEIGHT_DP * density;
        float margin = Tokens.SPACING_16 * density;
        float bottom = height - padBottom - Tokens.SPACING_12 * density;
        inputCapsule.set(margin, bottom - capsuleH, width - margin, bottom);
        ViaDraw.fillRoundRect(canvas, inputCapsule, Tokens.RADIUS_LARGE, getContext(), surfacePaint);
        ViaDraw.strokeRoundRect(canvas, inputCapsule, Tokens.RADIUS_LARGE, getContext(), chipStrokePaint);

        String placeholder = "输入消息…";
        ViaDraw.drawText(canvas, placeholder, inputCapsule.left + Tokens.SPACING_16 * density,
                baseline(inputCapsule, textTertiaryPaint), Paint.Align.LEFT, textTertiaryPaint);

        // 右侧发送按钮（自绘发送图标，M0 不接 IME）
        float sendSize = 32 * density;
        sendHit.set(inputCapsule.right - Tokens.SPACING_12 * density - sendSize,
                inputCapsule.centerY() - sendSize / 2f,
                inputCapsule.right - Tokens.SPACING_12 * density,
                inputCapsule.centerY() + sendSize / 2f);
        ViaDraw.drawIcon(canvas, sendIcon(), sendHit.centerX(), sendHit.centerY(), 20 * density, sendPaint);
    }

    private Path sendIcon() {
        Path p = new Path();
        p.moveTo(4.5f, 12f);
        p.lineTo(19.5f, 4.5f);
        p.lineTo(14.5f, 19.5f);
        p.lineTo(11.5f, 13.5f);
        p.close();
        return p;
    }

    private float baseline(RectF rect, Paint paint) {
        return rect.centerY() - (paint.ascent() + paint.descent()) / 2f;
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
