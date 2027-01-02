package com.termux.shell.shell;

/**
 * 切换浮层各屏状态摘要来源。打开浮层时每次取最新摘要。
 */
public interface ScreenSummaryProvider {

    /** 返回指定屏（0=agent 1=termux 2=files 3=browser）的状态摘要文本。 */
    String summaryFor(int screenIndex);
}
