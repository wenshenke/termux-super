package com.termux.shell.core.icons;

import android.graphics.Path;
import android.graphics.RectF;

/**
 * 24×24 网格矢量图标（线宽 1.75dp、圆头端点/圆角连接，单色描边）。
 * M0 仅定义实际用到的六个：grid / agent / termux / files / browser / close。
 * 坐标基于 24×24 网格，绘制时由 {@link com.termux.shell.core.ViaDraw#drawIcon} 缩放。
 */
public final class Icons {

    private Icons() {
    }

    /** 四宫格入口（顶栏左侧热区）。 */
    public static Path grid() {
        Path p = new Path();
        float left = 4.5f;
        float top = 4.5f;
        float size = 7f;
        float gap = 1f;
        p.addRect(left, top, left + size, top + size, Path.Direction.CW);
        p.addRect(left + size + gap, top, left + 2 * size + gap, top + size, Path.Direction.CW);
        p.addRect(left, top + size + gap, left + size, top + 2 * size + gap, Path.Direction.CW);
        p.addRect(left + size + gap, top + size + gap, left + 2 * size + gap, top + 2 * size + gap, Path.Direction.CW);
        return p;
    }

    /** Agent 四芒星节点。 */
    public static Path agent() {
        Path p = new Path();
        p.moveTo(12f, 3.5f);
        p.lineTo(14.2f, 9.8f);
        p.lineTo(20.5f, 12f);
        p.lineTo(14.2f, 14.2f);
        p.lineTo(12f, 20.5f);
        p.lineTo(9.8f, 14.2f);
        p.lineTo(3.5f, 12f);
        p.lineTo(9.8f, 9.8f);
        p.close();
        return p;
    }

    /** Termux 终端：圆角框内 `>_`。 */
    public static Path termux() {
        Path p = new Path();
        RectF box = new RectF(3.5f, 5f, 20.5f, 19f);
        p.addRoundRect(box, 3f, 3f, Path.Direction.CW);
        p.moveTo(8.5f, 9.5f);
        p.lineTo(11.5f, 12f);
        p.lineTo(8.5f, 14.5f);
        p.moveTo(13f, 14.5f);
        p.lineTo(16.5f, 14.5f);
        return p;
    }

    /** 文件：双叠文件夹。 */
    public static Path files() {
        Path p = new Path();
        // 后层文件夹
        p.moveTo(6.5f, 4.5f);
        p.lineTo(11f, 4.5f);
        p.lineTo(13f, 6.5f);
        p.lineTo(19.5f, 6.5f);
        p.lineTo(19.5f, 13f);
        p.lineTo(6.5f, 13f);
        p.close();
        // 前层文件夹
        p.moveTo(4.5f, 9.5f);
        p.lineTo(19.5f, 9.5f);
        p.lineTo(19.5f, 19.5f);
        p.lineTo(4.5f, 19.5f);
        p.close();
        return p;
    }

    /** 浏览器：罗盘圆环与指针。 */
    public static Path browser() {
        Path p = new Path();
        p.addCircle(12f, 12f, 8.5f, Path.Direction.CW);
        p.moveTo(15.5f, 8.5f);
        p.lineTo(13.3f, 13.3f);
        p.lineTo(8.5f, 15.5f);
        p.lineTo(10.7f, 10.7f);
        p.close();
        return p;
    }

    /** 关闭叉。 */
    public static Path close() {
        Path p = new Path();
        p.moveTo(7f, 7f);
        p.lineTo(17f, 17f);
        p.moveTo(17f, 7f);
        p.lineTo(7f, 17f);
        return p;
    }
}
