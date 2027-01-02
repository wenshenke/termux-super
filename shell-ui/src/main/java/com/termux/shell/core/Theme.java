package com.termux.shell.core;

import android.content.Context;
import android.content.res.Configuration;

/**
 * 解析当前深浅色模式下的色彩令牌。{@link #of(Context)} 依据系统
 * {@link Configuration#UI_MODE_NIGHT_MASK} 选择浅色 / 深色。
 */
public final class Theme {

    public final boolean dark;
    public final int bg;
    public final int surface;
    public final int surfaceSubtle;
    public final int textPrimary;
    public final int textSecondary;
    public final int textTertiary;
    public final int hairline;
    public final int accent;
    public final int accentSoft;
    public final int danger;
    public final int warning;
    public final int success;
    public final int diffAddBg;
    public final int diffDelBg;
    public final int scrim;

    private Theme(boolean dark) {
        this.dark = dark;
        if (dark) {
            bg = Tokens.Dark.BG;
            surface = Tokens.Dark.SURFACE;
            surfaceSubtle = Tokens.Dark.SURFACE_SUBTLE;
            textPrimary = Tokens.Dark.TEXT_PRIMARY;
            textSecondary = Tokens.Dark.TEXT_SECONDARY;
            textTertiary = Tokens.Dark.TEXT_TERTIARY;
            hairline = Tokens.Dark.HAIRLINE;
            accent = Tokens.Dark.ACCENT;
            accentSoft = Tokens.Dark.ACCENT_SOFT;
            danger = Tokens.Dark.DANGER;
            warning = Tokens.Dark.WARNING;
            success = Tokens.Dark.SUCCESS;
            diffAddBg = Tokens.Dark.DIFF_ADD_BG;
            diffDelBg = Tokens.Dark.DIFF_DEL_BG;
            scrim = Tokens.Dark.SCRIM;
        } else {
            bg = Tokens.Light.BG;
            surface = Tokens.Light.SURFACE;
            surfaceSubtle = Tokens.Light.SURFACE_SUBTLE;
            textPrimary = Tokens.Light.TEXT_PRIMARY;
            textSecondary = Tokens.Light.TEXT_SECONDARY;
            textTertiary = Tokens.Light.TEXT_TERTIARY;
            hairline = Tokens.Light.HAIRLINE;
            accent = Tokens.Light.ACCENT;
            accentSoft = Tokens.Light.ACCENT_SOFT;
            danger = Tokens.Light.DANGER;
            warning = Tokens.Light.WARNING;
            success = Tokens.Light.SUCCESS;
            diffAddBg = Tokens.Light.DIFF_ADD_BG;
            diffDelBg = Tokens.Light.DIFF_DEL_BG;
            scrim = Tokens.Light.SCRIM;
        }
    }

    public static Theme of(Context context) {
        Configuration config = context.getResources().getConfiguration();
        boolean night = (config.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        return new Theme(night);
    }
}
