package com.termux.shell.shell;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.view.animation.PathInterpolator;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;

import com.termux.shell.core.Theme;
import com.termux.shell.core.Tokens;
import com.termux.shell.core.ViaDraw;
import com.termux.shell.core.icons.Icons;

/**
 * 四屏切换浮层：scrim 遮罩 + 居中 2×2 卡片（图标 / 名称 / 状态摘要）。
 * 点卡片切换并收起；点遮罩收起；支持下滑关闭。每次打开时向 {@link ScreenSummaryProvider} 取最新摘要。
 */
public class ScreenSwitcherOverlay extends View {

    private static final int COUNT = 4;

    private final ScreenHostControl control;
    private final ScreenSummaryProvider summaryProvider;
    private final Theme theme;

    private final Paint scrimPaint;
    private final Paint cardPaint;
    private final Paint cardStrokePaint;
    private final Paint namePaint;
    private final Paint summaryPaint;
    private final Paint iconPaint;

    private final RectF[] cardRects = new RectF[COUNT];
    private String[] summaries;

    private final String[] names = {"Agent", "Termux", "文件", "浏览器"};
    private final android.graphics.Path[] icons = {Icons.agent(), Icons.termux(), Icons.files(), Icons.browser()};

    private float downY;
    private float dragY;
    private boolean dragging;
    private boolean showing;
    private ValueAnimator animator;

    public ScreenSwitcherOverlay(Context context, ScreenHostControl control, ScreenSummaryProvider provider) {
        super(context);
        this.control = control;
        this.summaryProvider = provider;
        this.theme = Theme.of(context);

        scrimPaint = ViaDraw.fillPaint(theme.scrim);
        cardPaint = ViaDraw.fillPaint(theme.surface);
        cardStrokePaint = ViaDraw.strokePaint(theme.hairline, Tokens.HAIRLINE_DP, context);
        namePaint = ViaDraw.textPaint(theme.textPrimary, Tokens.FONT_TITLE_SP, false, context);
        summaryPaint = ViaDraw.textPaint(theme.textSecondary, Tokens.FONT_META_SP, false, context);
        iconPaint = ViaDraw.strokePaint(theme.textPrimary, Tokens.ICON_STROKE_DP, context);

        for (int i = 0; i < COUNT; i++) {
            cardRects[i] = new RectF();
        }
        setVisibility(GONE);
    }

    public boolean isShowing() {
        return showing;
    }

    /** 打开浮层并取最新摘要。 */
    public void show() {
        summaries = new String[COUNT];
        for (int i = 0; i < COUNT; i++) {
            summaries[i] = summaryProvider.summaryFor(i);
        }
        setVisibility(VISIBLE);
        showing = true;
        dragY = 0f;
        dragging = false;
        startAnimation(true);
        invalidate();
    }

    /** 收起浮层。 */
    public void hide() {
        showing = false;
        startAnimation(false);
        invalidate();
    }

    private void startAnimation(boolean open) {
        if (animator != null) {
            animator.cancel();
        }
        float density = getResources().getDisplayMetrics().density;
        animator = ValueAnimator.ofFloat(open ? 0f : 1f, open ? 1f : 0f);
        animator.setDuration(Tokens.ANIM_OVERLAY_MS);
        animator.setInterpolator(new PathInterpolator(0.2f, 0f, 0f, 1f));
        animator.addUpdateListener(new ValueAnimator.AnimatorUpdateListener() {
            @Override
            public void onAnimationUpdate(ValueAnimator animation) {
                float v = (float) animation.getAnimatedValue();
                setAlpha(v);
                setTranslationY((1f - v) * Tokens.SPACING_24 * density);
                invalidate();
            }
        });
        if (!open) {
            animator.addListener(new android.animation.AnimatorListenerAdapter() {
                @Override
                public void onAnimationEnd(android.animation.Animator animation) {
                    setVisibility(GONE);
                    setTranslationY(0f);
                }
            });
        }
        animator.start();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        float density = getResources().getDisplayMetrics().density;
        float width = getWidth();
        float height = getHeight();
        canvas.drawRect(0, 0, width, height, scrimPaint);

        float cardW = 140 * density;
        float cardH = 88 * density;
        float gap = Tokens.SPACING_12 * density;
        float totalW = 2 * cardW + gap;
        float totalH = 2 * cardH + gap;
        float startX = (width - totalW) / 2f;
        float startY = (height - totalH) / 2f;

        for (int i = 0; i < COUNT; i++) {
            int col = i % 2;
            int row = i / 2;
            RectF rect = cardRects[i];
            rect.set(startX + col * (cardW + gap), startY + row * (cardH + gap),
                    startX + col * (cardW + gap) + cardW, startY + row * (cardH + gap) + cardH);

            ViaDraw.fillRoundRect(canvas, rect, Tokens.RADIUS_MEDIUM, getContext(), cardPaint);
            ViaDraw.strokeRoundRect(canvas, rect, Tokens.RADIUS_MEDIUM, getContext(), cardStrokePaint);

            float iconSize = 24 * density;
            float iconX = rect.left + Tokens.SPACING_16 * density;
            float iconCy = rect.centerY();
            ViaDraw.drawIcon(canvas, icons[i], iconX + iconSize / 2f, iconCy, iconSize, iconPaint);

            float textX = iconX + iconSize + Tokens.SPACING_12 * density;
            float nameY = rect.centerY() - density;
            ViaDraw.drawText(canvas, names[i], textX, nameY, Paint.Align.LEFT, namePaint);
            String summary = summaries != null ? summaries[i] : "";
            ViaDraw.drawText(canvas, summary, textX, nameY + Tokens.SPACING_16 * density,
                    Paint.Align.LEFT, summaryPaint);
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        float touchSlop = ViewConfiguration.get(getContext()).getScaledTouchSlop();
        switch (event.getAction()) {
            case MotionEvent.ACTION_DOWN:
                downY = event.getY();
                dragY = 0f;
                dragging = false;
                return true;
            case MotionEvent.ACTION_MOVE: {
                if (!showing) {
                    return true;
                }
                float dy = event.getY() - downY;
                if (!dragging && dy > touchSlop) {
                    dragging = true;
                }
                if (dragging) {
                    dragY = Math.max(0f, dy);
                    setTranslationY(dragY);
                    if (dragY > 40 * getResources().getDisplayMetrics().density) {
                        hide();
                    }
                    invalidate();
                }
                return true;
            }
            case MotionEvent.ACTION_UP: {
                if (dragging) {
                    if (dragY <= 40 * getResources().getDisplayMetrics().density) {
                        setTranslationY(0f);
                    }
                    return true;
                }
                int hit = hitCard(event.getX(), event.getY());
                if (hit >= 0) {
                    control.selectScreen(hit);
                }
                hide();
                return true;
            }
            case MotionEvent.ACTION_CANCEL:
                hide();
                return true;
            default:
                return super.onTouchEvent(event);
        }
    }

    private int hitCard(float x, float y) {
        for (int i = 0; i < COUNT; i++) {
            if (cardRects[i].contains(x, y)) {
                return i;
            }
        }
        return -1;
    }
}
