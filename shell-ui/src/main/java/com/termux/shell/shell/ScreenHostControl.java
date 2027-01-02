package com.termux.shell.shell;

/**
 * 页面视图回调宿主的控制接口：打开切换浮层、切屏、读取当前屏。
 */
public interface ScreenHostControl {

    /** 打开四屏切换浮层。 */
    void openSwitcher();

    /** 切换到指定屏（0=agent 1=termux 2=files 3=browser）。 */
    void selectScreen(int index);

    /** 当前屏索引。 */
    int currentScreen();
}
