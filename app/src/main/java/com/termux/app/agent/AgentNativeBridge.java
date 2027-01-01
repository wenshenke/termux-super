package com.termux.app.agent;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.os.Handler;
import android.os.Looper;
import android.os.Vibrator;
import android.util.SparseArray;

import com.termux.app.browser.BrowserActivity;

import java.lang.ref.WeakReference;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;

/**
 * Java ↔ Rust JNI 桥接层（冻结契约 A）。
 * <p>
 * 本类只承担：native 方法声明、Rust 回调 Java 的静态入口、主线程分发、pageId → 视图注册表。
 * 不含任何业务逻辑。所有 native 方法由 {@code libtermux_agent.so}（android-shell）导出同名符号。
 * <p>
 * 线程约定：
 * <ul>
 *     <li>native 方法可在任意线程被 Java 调用；Rust 回调 Java 的静态方法可能来自任意后台线程，
 *     本类统一分发到主线程后再投递监听者 / 视图。</li>
 *     <li>{@link #onAgentEvent(String)} 事件字符串原样透传，不做解析。</li>
 * </ul>
 */
public final class AgentNativeBridge {

    private static final String LOG_TAG = "TermuxAgent";

    /** Rust → Java 事件监听者。回调发生在主线程。 */
    public interface AgentEventListener {
        /**
         * 收到 Rust 侧事件。
         *
         * @param eventJson 事件 JSON 字符串，结构由 Rust 侧协议定义
         */
        void onAgentEvent(String eventJson);
    }

    private static final Handler MAIN_HANDLER = new Handler(Looper.getMainLooper());
    private static final List<AgentEventListener> LISTENERS = new CopyOnWriteArrayList<>();
    private static final SparseArray<WeakReference<RustCanvasView>> PAGE_VIEWS = new SparseArray<>();
    private static final List<WeakReference<AgentPagerHostView>> PAGER_HOSTS = new CopyOnWriteArrayList<>();

    private static volatile Context sAppContext;
    private static volatile Vibrator sVibrator;

    private AgentNativeBridge() {
    }

    // ======================================================================
    // Native 方法（由 libtermux_agent.so 实现）
    // ======================================================================

    /**
     * 初始化 Rust 运行时。
     *
     * @param filesDir   App files 目录绝对路径
     * @param cacheDir   App cache 目录绝对路径
     * @param homeDir    Termux 家目录绝对路径（$HOME）
     * @param prefixDir  Termux prefix 目录绝对路径（$PREFIX）
     * @param nativeLibDir 原生库目录（applicationInfo.nativeLibraryDir）
     * @param versionName 应用版本名
     * @param mode       0=主进程，1=:browser 进程仅 UI 渲染层
     * @return 初始化是否成功
     */
    public static native boolean nativeInit(String filesDir, String cacheDir, String homeDir,
                                            String prefixDir, String nativeLibDir,
                                            String versionName, int mode);

    /**
     * 同步向 Rust 下发命令。
     *
     * @param commandJson 命令 JSON
     * @return 回复 JSON；异步命令返回 {@code null}
     */
    public static native String nativeSendCommand(String commandJson);

    /**
     * 通知 Rust UI 附着 / 脱离。
     *
     * @param attached 是否附着
     */
    public static native void nativeSetUiAttached(boolean attached);

    /**
     * 把系统暗色模式状态转发给 Rust UI 层（初始化时调用一次；配置变化时再次调用）。
     *
     * @param dark 当前系统是否处于深色模式
     */
    public static native void nativeSetSystemDarkMode(boolean dark);

    /**
     * 请求 Rust 把指定页渲染进传入的 Bitmap。
     *
     * @param pageId  页 ID（见 {@link AgentPageIds}）
     * @param bitmap  与视图等大的 ARGB_8888 预乘缓冲
     * @param density 屏幕密度
     * @param timeMs  当前时间戳（uptimeMillis）
     * @return {@code true} 表示已有内容可上屏；{@code false} 时宿主画兜底背景色
     */
    public static native boolean nativeRenderPage(int pageId, android.graphics.Bitmap bitmap,
                                                  float density, long timeMs);

    /**
     * 转发触摸事件。
     *
     * @param pageId    页 ID
     * @param action    0=down，1=move，2=up，3=cancel
     * @param pointerId 指针 ID
     * @param x         视图内像素 x
     * @param y         视图内像素 y
     * @param timeMs    事件时间戳（uptimeMillis）
     */
    public static native void nativeTouchEvent(int pageId, int action, int pointerId,
                                                float x, float y, long timeMs);

    /**
     * 转发 IME 命令。
     *
     * @param pageId  页 ID
     * @param method  IME 方法名（setComposing / commit / finishComposing 等）
     * @param argsJson 参数 JSON
     * @return 结果 JSON；无内容时可为 {@code null}
     */
    public static native String nativeImeCommand(int pageId, String method, String argsJson);

    /**
     * 转发硬件按键。
     *
     * @param pageId   页 ID
     * @param keyCode  Android 键码
     * @param action   KeyEvent.ACTION_DOWN / ACTION_UP
     * @return {@code true} 表示按键已被 Rust 消费
     */
    public static native boolean nativeHandleKey(int pageId, int keyCode, int action);

    /**
     * 通知 App 前后台切换。
     *
     * @param foreground 是否在前台
     */
    public static native void nativeOnAppForeground(boolean foreground);

    /**
     * 接收来自 :browser 进程的浏览器事件（主进程 Rust 处理）。
     *
     * @param eventJson 事件 JSON
     */
    public static native void nativeOnBrowserEvent(String eventJson);

    /**
     * 关闭 Rust 运行时。
     */
    public static native void nativeShutdown();

    /**
     * 仅 mode=1（:browser 进程渲染层）使用：取出 Rust 渲染层产生的下一个 UI 动作 JSON。
     *
     * @return 动作 JSON（back / forward / reload / stop / open_url / switch_tab /
     * toggle_tabs / close_tab / copy_url 等）；无动作为 {@code null}
     */
    public static native String nativePollBrowserUiAction();

    /**
     * 由浏览器进程回传当前页状态（URL / 标题 / 是否安全 / 前后进可用性）给 Rust 渲染层。
     *
     * @param stateJson 页面状态 JSON
     */
    public static native void nativeBrowserState(String stateJson);

    // ======================================================================
    // Rust → Java 静态回调入口（可能来自任意线程，统一转主线程）
    // ======================================================================

    /** Rust 回调：投递 Agent 事件给主线程监听者。 */
    public static void onAgentEvent(String eventJson) {
        MAIN_HANDLER.post(() -> {
            for (AgentEventListener listener : LISTENERS) {
                try {
                    listener.onAgentEvent(eventJson);
                } catch (Throwable t) {
                    // 单个监听者异常不影响其他监听者
                }
            }
        });
    }

    /** Rust 回调：请求指定页重绘。 */
    public static void onUiInvalidate(int pageId) {
        MAIN_HANDLER.post(() -> {
            WeakReference<RustCanvasView> ref = PAGE_VIEWS.get(pageId);
            if (ref == null) return;
            RustCanvasView view = ref.get();
            if (view != null) {
                view.postInvalidateOnAnimation();
            }
        });
    }

    /** Rust 回调：主线程触发轻震动。 */
    public static void onHapticFeedback(int ms) {
        MAIN_HANDLER.post(() -> {
            Vibrator vibrator = getVibrator();
            if (vibrator != null && ms > 0) {
                vibrator.vibrate(ms);
            }
        });
    }

    /** Rust 回调：请求宿主切换到指定页（0..3）。 */
    public static void onRequestPageSwitch(int pageIndex) {
        MAIN_HANDLER.post(() -> {
            for (WeakReference<AgentPagerHostView> hostRef : PAGER_HOSTS) {
                AgentPagerHostView host = hostRef.get();
                if (host != null) {
                    host.setCurrentItem(pageIndex, true);
                }
            }
        });
    }

    /** Rust 回调：拉起 :browser 进程全屏浏览指定标签。 */
    public static void onOpenBrowserTab(String tabId) {
        MAIN_HANDLER.post(() -> {
            Context context = sAppContext;
            if (context == null) return;
            Intent intent = new Intent(context, BrowserActivity.class);
            if (tabId != null) intent.putExtra(BrowserActivity.EXTRA_TAB_ID, tabId);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(intent);
        });
    }

    /** Rust 回调：通知 Agent 运行状态切换（true=运行中，拉起前台服务；false=结束，停止服务）。 */
    public static void onAgentRunState(boolean running) {
        MAIN_HANDLER.post(() -> {
            Context context = sAppContext;
            if (context == null) return;
            try {
                if (running) {
                    AgentHostService.start(context);
                } else {
                    AgentHostService.stop(context);
                }
            } catch (Throwable t) {
                // 前台服务不可用不打断 Agent 运行
            }
        });
    }

    /** Rust 回调：把文本写入系统剪贴板。 */
    public static void onCopyToClipboard(String text) {
        MAIN_HANDLER.post(() -> {
            Context context = sAppContext;
            if (context == null || text == null) return;
            try {
                ClipboardManager clipboard = (ClipboardManager)
                        context.getSystemService(Context.CLIPBOARD_SERVICE);
                if (clipboard != null) {
                    clipboard.setPrimaryClip(ClipData.newPlainText("termux-agent", text));
                }
            } catch (Throwable t) {
                // 剪贴板不可用不打断业务流程
            }
        });
    }

    // ======================================================================
    // 监听者注册
    // ======================================================================

    /** 注册 Agent 事件监听者（主线程回调）。 */
    public static void addListener(AgentEventListener listener) {
        if (listener != null && !LISTENERS.contains(listener)) {
            LISTENERS.add(listener);
        }
    }

    /** 移除 Agent 事件监听者。 */
    public static void removeListener(AgentEventListener listener) {
        LISTENERS.remove(listener);
    }

    // ======================================================================
    // pageId → 视图注册表
    // ======================================================================

    /** 注册页视图（视图附着窗口时调用）。 */
    public static void registerPageView(int pageId, RustCanvasView view) {
        PAGE_VIEWS.put(pageId, new WeakReference<>(view));
    }

    /** 注销页视图（视图脱离窗口时调用）。 */
    public static void unregisterPageView(int pageId) {
        PAGE_VIEWS.remove(pageId);
    }

    /** 取指定页当前注册的视图，未注册返回 {@code null}。 */
    public static RustCanvasView getPageView(int pageId) {
        WeakReference<RustCanvasView> ref = PAGE_VIEWS.get(pageId);
        return ref == null ? null : ref.get();
    }

    // ======================================================================
    // 宿主容器注册
    // ======================================================================

    /** 注册四屏宿主容器。 */
    public static void registerPagerHost(AgentPagerHostView host) {
        if (host != null) {
            PAGER_HOSTS.add(new WeakReference<>(host));
        }
    }

    /** 注销四屏宿主容器。 */
    public static void unregisterPagerHost(AgentPagerHostView host) {
        for (WeakReference<AgentPagerHostView> ref : PAGER_HOSTS) {
            if (ref.get() == host) {
                PAGER_HOSTS.remove(ref);
                break;
            }
        }
    }

    // ======================================================================
    // 上下文（由 {@link AgentRuntimeHolder} 初始化时设置）
    // ======================================================================

    /** 设置全局 Application 上下文。 */
    public static void setApplicationContext(Context context) {
        sAppContext = context == null ? null : context.getApplicationContext();
        sVibrator = null;
    }

    private static Vibrator getVibrator() {
        if (sVibrator == null && sAppContext != null) {
            sVibrator = (Vibrator) sAppContext.getSystemService(Context.VIBRATOR_SERVICE);
        }
        return sVibrator;
    }

    /** 取得初始化所在模式（供日志与调试参考）。 */
    static String getLogTag() {
        return LOG_TAG;
    }
}
