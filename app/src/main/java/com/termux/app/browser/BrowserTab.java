package com.termux.app.browser;

import android.webkit.WebView;

import java.util.ArrayDeque;
import java.util.Deque;
import java.util.List;

/**
 * 浏览器标签持有体：一个 {@link WebView} 及其状态元数据。
 * <p>
 * 所有字段只在 :browser 进程主线程访问。
 */
public final class BrowserTab {

    /** 单标签环形日志最大条数。 */
    public static final int MAX_CONSOLE_LOGS = 200;

    public final String tabId;
    public final WebView webView;
    public final long createdAt;

    public String url;
    public String title;
    public String domain;
    public String screenshotPath;
    public boolean agentActive;
    public boolean loading;
    public boolean consoleEnabled = true;

    private final Deque<ConsoleEntry> consoleLogs = new ArrayDeque<>(MAX_CONSOLE_LOGS);

    public BrowserTab(String tabId, WebView webView, String url) {
        this.tabId = tabId;
        this.webView = webView;
        this.url = url;
        this.createdAt = System.currentTimeMillis();
    }

    /** 追加一条 console 日志（环形覆盖最旧记录）。 */
    public synchronized void addConsoleLog(String level, String message, long timeMs) {
        if (consoleLogs.size() >= MAX_CONSOLE_LOGS) {
            consoleLogs.removeFirst();
        }
        consoleLogs.addLast(new ConsoleEntry(level, message, timeMs));
    }

    /** 取当前 console 日志副本。 */
    public synchronized List<ConsoleEntry> getConsoleLogs() {
        return new java.util.ArrayList<>(consoleLogs);
    }

    /** 清空 console 日志。 */
    public synchronized void clearConsoleLogs() {
        consoleLogs.clear();
    }

    /** 单条 console 日志。 */
    public static final class ConsoleEntry {
        public final String level;
        public final String message;
        public final long timeMs;

        public ConsoleEntry(String level, String message, long timeMs) {
            this.level = level;
            this.message = message;
            this.timeMs = timeMs;
        }
    }
}
