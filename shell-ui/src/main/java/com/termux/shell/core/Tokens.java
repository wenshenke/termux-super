package com.termux.shell.core;

/**
 * ViaCore 设计令牌（设计 6.2）：浅/深色色彩令牌、间距、圆角、线宽、高度、字号与动效常量。
 * 全部为不可变静态常量，单位：dp / sp / ms。
 */
public final class Tokens {

    private Tokens() {
    }

    // ---- 间距（4dp 网格，dp）----
    public static final int SPACING_4 = 4;
    public static final int SPACING_8 = 8;
    public static final int SPACING_12 = 12;
    public static final int SPACING_16 = 16;
    public static final int SPACING_20 = 20;
    public static final int SPACING_24 = 24;
    public static final int SPACING_32 = 32;
    public static final int SPACING_40 = 40;

    // ---- 圆角（dp）----
    public static final int RADIUS_SMALL = 6;
    public static final int RADIUS_MEDIUM = 10;
    public static final int RADIUS_LARGE = 16;

    // ---- 线宽（dp）----
    public static final float HAIRLINE_DP = 0.75f;
    public static final float CONTROL_STROKE_DP = 1f;
    public static final float ICON_STROKE_DP = 1.75f;
    public static final float ACCENT_LINE_DP = 2f;

    // ---- 高度（dp）----
    public static final int TOPBAR_HEIGHT_DP = 46;
    public static final int TOOLBAR_HEIGHT_DP = 44;
    public static final int LIST_ROW_HEIGHT_DP = 56;
    public static final int TOUCH_TARGET_DP = 40;

    // ---- 字号（sp）----
    public static final int FONT_BODY_SP = 14;
    public static final int FONT_TITLE_SP = 15;
    public static final int FONT_META_SP = 12;
    public static final int FONT_TINY_SP = 11;
    public static final int FONT_CODE_SP = 13;

    // ---- 动效（ms）----
    public static final long ANIM_PRESS_MS = 100;
    public static final long ANIM_EXPAND_MS = 180;
    public static final long ANIM_OVERLAY_MS = 220;
    public static final long ANIM_SCREEN_MS = 260;

    // ---- 浅色色彩令牌 ----
    public static final class Light {
        public static final int BG = 0xFFF6F6F4;
        public static final int SURFACE = 0xFFFFFFFF;
        public static final int SURFACE_SUBTLE = 0xFFEFEFF0;
        public static final int TEXT_PRIMARY = 0xFF17191C;
        public static final int TEXT_SECONDARY = 0xFF6D7278;
        public static final int TEXT_TERTIARY = 0xFFA0A5AB;
        public static final int HAIRLINE = 0xFFE3E4E6;
        public static final int ACCENT = 0xFF0E7C66;
        public static final int ACCENT_SOFT = 0xFFE4F3EE;
        public static final int DANGER = 0xFFC8403A;
        public static final int WARNING = 0xFFB07A1E;
        public static final int SUCCESS = 0xFF2B8A57;
        public static final int DIFF_ADD_BG = 0xFFE8F5EE;
        public static final int DIFF_DEL_BG = 0xFFFBECEB;
        public static final int SCRIM = 0x47000000; // rgba(0,0,0,0.28)
    }

    // ---- 深色色彩令牌 ----
    public static final class Dark {
        public static final int BG = 0xFF0A0B0C;
        public static final int SURFACE = 0xFF121417;
        public static final int SURFACE_SUBTLE = 0xFF181B1F;
        public static final int TEXT_PRIMARY = 0xFFE9EBEE;
        public static final int TEXT_SECONDARY = 0xFF878E98;
        public static final int TEXT_TERTIARY = 0xFF5D646E;
        public static final int HAIRLINE = 0xFF24282E;
        public static final int ACCENT = 0xFF3CCF9E;
        public static final int ACCENT_SOFT = 0xFF14332A;
        public static final int DANGER = 0xFFE56B64;
        public static final int WARNING = 0xFFE0A84B;
        public static final int SUCCESS = 0xFF4CC38A;
        public static final int DIFF_ADD_BG = 0xFF132C21;
        public static final int DIFF_DEL_BG = 0xFF331B1B;
        public static final int SCRIM = 0x8C000000; // rgba(0,0,0,0.55)
    }
}
