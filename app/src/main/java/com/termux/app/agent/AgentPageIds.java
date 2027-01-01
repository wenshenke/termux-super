package com.termux.app.agent;

/**
 * 冻结契约 B：Rust 渲染页 ID 常量。
 * <p>
 * 页 ID 与 Rust 侧 android-shell 约定一致，Java 侧不得更改数值。
 */
public final class AgentPageIds {

    /** 第 1 屏：Agent 对话屏（Rust 自绘）。 */
    public static final int PAGE_AGENT = 1;

    /** 第 2 屏：原生终端页（无 Rust 绘制，仅作占位标识）。 */
    public static final int PAGE_TERMINAL = 2;

    /** 第 3 屏：文件管理器屏（Rust 自绘）。 */
    public static final int PAGE_FILES = 3;

    /** 第 4 屏：主进程浏览器面板屏（Rust 自绘）。 */
    public static final int PAGE_BROWSER_PANEL = 4;

    /** {@code :browser} 进程全屏浏览界面顶栏（Rust 自绘）。 */
    public static final int PAGE_BROWSER_TOP = 40;

    /** {@code :browser} 进程全屏浏览界面底栏（Rust 自绘）。 */
    public static final int PAGE_BROWSER_BOTTOM = 41;

    /** 终端屏自绘 chrome（可选，是否使用由宿主决定）。 */
    public static final int PAGE_TERMINAL_CHROME = 50;

    private AgentPageIds() {
    }
}
