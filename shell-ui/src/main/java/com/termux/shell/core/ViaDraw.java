package com.termux.shell.core;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;

/**
 * 自绘绘制 helper：dp 换算、Paint 构造、圆角矩形填充/描边、文本测量与绘制、Path 图标绘制。
 * 所有 Paint 由调用方持有复用；本类不持有全局 Paint 实例。
 */
public final class ViaDraw {

    private ViaDraw() {
    }

    public static float dp(Context context, float dp) {
        return dp * context.getResources().getDisplayMetrics().density;
    }

    public static Paint fillPaint(int color) {
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(color);
        return paint;
    }

    public static Paint strokePaint(int color, float strokeDp, Context context) {
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setStyle(Paint.Style.STROKE);
        paint.setColor(color);
        paint.setStrokeWidth(dp(context, strokeDp));
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        return paint;
    }

    public static Paint textPaint(int color, int sp, boolean bold, Context context) {
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setColor(color);
        paint.setTextSize(dp(context, sp));
        paint.setTypeface(bold ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
        return paint;
    }

    public static void fillRoundRect(Canvas canvas, RectF rect, float radiusDp, Context context, Paint paint) {
        float radius = dp(context, radiusDp);
        canvas.drawRoundRect(rect, radius, radius, paint);
    }

    public static void strokeRoundRect(Canvas canvas, RectF rect, float radiusDp, Context context, Paint paint) {
        float radius = dp(context, radiusDp);
        canvas.drawRoundRect(rect, radius, radius, paint);
    }

    public static float measureText(Paint paint, CharSequence text) {
        return paint.measureText(text, 0, text.length());
    }

    public static void drawText(Canvas canvas, CharSequence text, float x, float baselineY,
                                Paint.Align align, Paint paint) {
        paint.setTextAlign(align);
        canvas.drawText(text, 0, text.length(), x, baselineY, paint);
    }

    /**
     * 在 24×24 网格 Path 上按目标尺寸居中绘制图标。
     *
     * @param cx    图标中心 x（px）
     * @param cy    图标中心 y（px）
     * @param sizePx 图标边长（px）
     */
    public static void drawIcon(Canvas canvas, Path icon, float cx, float cy, float sizePx, Paint paint) {
        canvas.save();
        canvas.translate(cx - sizePx / 2f, cy - sizePx / 2f);
        canvas.scale(sizePx / 24f, sizePx / 24f);
        canvas.drawPath(icon, paint);
        canvas.restore();
    }
}
