package com.termux.app.browser;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.IBinder;
import android.os.RemoteException;

import com.termux.app.agent.AgentNativeBridge;
import com.termux.shared.logger.Logger;

import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * 主进程内访问 {@code :browser} 进程 {@link BrowserService} 的单例客户端。
 * <p>
 * 首次调用时通过 {@link Context#bindService} 拉起 :browser 进程并等待绑定完成；
 * 连接断开后自动重绑并重试一次。浏览器事件经回调转发给本地监听者与 Rust 侧。
 */
public final class BrowserBridgeClient {

    private static final String LOG_TAG = "TermuxBrowser";
    private static final long CONNECT_TIMEOUT_MS = 5000L;

    /** 浏览器事件监听者（主线程之外的任意回调线程）。 */
    public interface Listener {
        /**
         * @param eventJson 事件 JSON
         */
        void onBrowserEvent(String eventJson);
    }

    private static final List<Listener> LISTENERS = new CopyOnWriteArrayList<>();

    private static Context sContext;
    private static IBrowserBridge sBridge;
    private static volatile boolean sBound;
    private static CountDownLatch sConnectLatch = new CountDownLatch(1);
    private static final Object sLock = new Object();

    private static final IBrowserBridgeCallback.Stub sCallback = new IBrowserBridgeCallback.Stub() {
        @Override
        public void onBrowserEvent(String eventJson) {
            forwardEvent(eventJson);
        }
    };

    private static final ServiceConnection sConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            synchronized (sLock) {
                sBridge = IBrowserBridge.Stub.asInterface(service);
                sBound = true;
                try {
                    sBridge.setCallback(sCallback);
                } catch (RemoteException e) {
                    Logger.logDebug(LOG_TAG, "setCallback failed: " + e.getMessage());
                }
                sConnectLatch.countDown();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            synchronized (sLock) {
                sBridge = null;
                sBound = false;
                sConnectLatch = new CountDownLatch(1);
            }
        }
    };

    private BrowserBridgeClient() {
    }

    /** 初始化客户端持有 Application 上下文（在主进程 Application / Activity 尽早调用）。 */
    public static void init(Context context) {
        if (sContext == null && context != null) {
            sContext = context.getApplicationContext();
        }
    }

    /**
     * 确保与 :browser 服务已绑定（不启动 Activity，仅后台绑定）。
     *
     * @return {@code true} 表示已就绪
     */
    public static boolean ensureBound() {
        init(sContext);
        synchronized (sLock) {
            if (sBridge != null) return true;
        }
        bindOnce();
        return awaitConnected();
    }

    private static void bindOnce() {
        synchronized (sLock) {
            if (sContext == null || sBridge != null) return;
            Intent intent = new Intent(sContext, BrowserService.class);
            try {
                sContext.bindService(intent, sConnection, Context.BIND_AUTO_CREATE);
            } catch (Throwable t) {
                Logger.logStackTraceWithMessage(LOG_TAG, "bind browser service failed", t);
            }
        }
    }

    private static boolean awaitConnected() {
        try {
            return sConnectLatch.await(CONNECT_TIMEOUT_MS, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    /**
     * 同步调用浏览器方法，返回统一 JSON 信封。
     *
     * @param method  方法名
     * @param argsJson 参数 JSON
     * @return JSON 信封；连接失败返回 {@code {"ok":false,"error":{...}}}
     */
    public static String call(String method, String argsJson) {
        if (!ensureBound()) {
            return envelopeError("internal", "浏览器进程未连接", "可稍后重试");
        }
        IBrowserBridge bridge;
        synchronized (sLock) {
            bridge = sBridge;
        }
        if (bridge == null) {
            return envelopeError("internal", "浏览器桥接为空", null);
        }
        try {
            return bridge.call(method, argsJson);
        } catch (RemoteException | RuntimeException e) {
            Logger.logDebug(LOG_TAG, "browser call failed, rebind once: " + e.getMessage());
            rebind();
            return retryOnce(method, argsJson);
        }
    }

    private static String retryOnce(String method, String argsJson) {
        if (!ensureBound()) {
            return envelopeError("internal", "浏览器重连失败", "请稍后重试");
        }
        IBrowserBridge bridge;
        synchronized (sLock) {
            bridge = sBridge;
        }
        if (bridge == null) return envelopeError("internal", "浏览器桥接为空", null);
        try {
            return bridge.call(method, argsJson);
        } catch (RemoteException | RuntimeException e) {
            Logger.logStackTraceWithMessage(LOG_TAG, "browser retry failed", e);
            return envelopeError("internal", "浏览器调用失败", e.getMessage());
        }
    }

    private static void rebind() {
        synchronized (sLock) {
            if (sContext != null) {
                try {
                    sContext.unbindService(sConnection);
                } catch (Throwable ignored) {
                }
            }
            sBridge = null;
            sBound = false;
            sConnectLatch = new CountDownLatch(1);
        }
        bindOnce();
    }

    /** 注册事件监听者。 */
    public static void addListener(Listener listener) {
        if (listener != null && !LISTENERS.contains(listener)) {
            LISTENERS.add(listener);
        }
    }

    /** 移除事件监听者。 */
    public static void removeListener(Listener listener) {
        LISTENERS.remove(listener);
    }

    /** 当前是否已绑定。 */
    public static boolean isBound() {
        return sBound && sBridge != null;
    }

    private static void forwardEvent(String eventJson) {
        for (Listener listener : LISTENERS) {
            try {
                listener.onBrowserEvent(eventJson);
            } catch (Throwable ignored) {
            }
        }
        try {
            AgentNativeBridge.nativeOnBrowserEvent(eventJson);
        } catch (Throwable t) {
            // Rust 侧未就绪时忽略（UnsatisfiedLinkError 等）
            Logger.logDebug(LOG_TAG, "forward browser event to native skipped: " + t.getMessage());
        }
    }

    private static String envelopeError(String code, String message, String hint) {
        StringBuilder sb = new StringBuilder();
        sb.append("{\"ok\":false,\"error\":{\"code\":\"").append(code)
            .append("\",\"message\":\"").append(escape(message));
        if (hint != null) sb.append("\",\"hint\":\"").append(escape(hint));
        sb.append("\"}}");
        return sb.toString();
    }

    private static String escape(String input) {
        if (input == null) return "";
        return input.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n");
    }
}
