package com.termux.shell;

import android.app.Activity;
import android.content.Intent;
import android.text.TextUtils;
import android.util.Log;

import com.termux.shell.shell.FourScreenHost;

import java.lang.ref.WeakReference;

/**
 * 四屏宿主唯一对外入口。app 模块通过 {@link #install(Activity)} 挂载宿主，
 * 生命周期回调经静态方法转发；宿主引用以弱持有，Activity 重建时自动释放。
 */
public final class ShellHost {

    private static final String TAG = "ShellHost";
    private static final String EXTRA_FAILSAFE_SESSION = "com.termux.app.failsafe_session";
    private static final String EXTRA_SESSION_ACTION = "com.termux.execute.session_action";

    private static WeakReference<FourScreenHost> sHostRef;
    private static boolean sEnvironmentReady = false;
    private static String sStatusText = "环境准备中";
    private static int sCurrentScreen = 0;

    private ShellHost() {
    }

    /**
     * 解析原版 activity_termux 布局并构建四屏宿主，替换 Activity 内容视图。
     * 带终端标志的 Intent 落第 2 屏（index 1），否则落第 1 屏（index 0）。
     *
     * @throws IllegalStateException 解析不到原版布局 id 时抛出。
     */
    public static void install(Activity activity) {
        int layoutId = activity.getResources().getIdentifier("activity_termux", "layout",
                activity.getPackageName());
        if (layoutId == 0) {
            throw new IllegalStateException("layout activity_termux not found for package "
                    + activity.getPackageName());
        }
        FourScreenHost host = new FourScreenHost(activity, layoutId);
        int initial = isTerminalIntent(activity.getIntent()) ? 1 : 0;
        host.selectScreen(initial, false);
        activity.setContentView(host);
        sHostRef = new WeakReference<FourScreenHost>(host);
        sCurrentScreen = initial;
    }

    /** 前后台切换回调；M0 无后台状态维护，幂等空实现，可在 install 前调用。 */
    public static void onForegroundChanged(boolean foreground) {
    }

    /** 新 Intent：带终端标志时切到第 2 屏；不改变原版 getIntent 语义，不调用 setIntent。 */
    public static void onNewIntent(Intent intent) {
        if (isTerminalIntent(intent)) {
            FourScreenHost host = getHost();
            if (host != null) {
                host.selectScreen(1, true);
            }
        }
    }

    /** 内核装配完成后更新环境状态；页面在下一次绘制时读取并刷新。 */
    public static void setEnvironmentReady(boolean ready, String statusText) {
        sEnvironmentReady = ready;
        sStatusText = !TextUtils.isEmpty(statusText) ? statusText
                : (ready ? "就绪" : "环境准备中");
        FourScreenHost host = getHost();
        if (host != null) {
            host.postInvalidate();
        }
    }

    public static boolean isEnvironmentReady() {
        return sEnvironmentReady;
    }

    /** 当前环境状态摘要文本（供 Agent 屏空态与切换浮层读取）。 */
    public static String environmentStatusText() {
        return sStatusText;
    }

    /** 当前屏：0=agent 1=termux 2=files 3=browser；未 install 返回 0。 */
    public static int currentScreen() {
        return sCurrentScreen;
    }

    public static void onHostScreenSelected(int index) {
        sCurrentScreen = index;
        Log.i(TAG, "screen=" + screenId(index));
    }

    public static void onHostDetached(FourScreenHost host) {
        if (sHostRef != null && sHostRef.get() == host) {
            sHostRef.clear();
        }
    }

    private static FourScreenHost getHost() {
        return sHostRef == null ? null : sHostRef.get();
    }

    private static boolean isTerminalIntent(Intent intent) {
        if (intent == null) {
            return false;
        }
        if (Intent.ACTION_RUN.equals(intent.getAction())) {
            return true;
        }
        if (intent.getBooleanExtra(EXTRA_FAILSAFE_SESSION, false)) {
            return true;
        }
        if (intent.hasExtra(EXTRA_SESSION_ACTION)) {
            return true;
        }
        return false;
    }

    private static String screenId(int index) {
        switch (index) {
            case 0:
                return "agent";
            case 1:
                return "termux";
            case 2:
                return "files";
            default:
                return "browser";
        }
    }
}
