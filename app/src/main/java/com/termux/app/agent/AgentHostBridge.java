package com.termux.app.agent;

import android.content.Context;
import android.os.PowerManager;
import android.util.Log;

import com.termux.app.browser.BrowserBridgeClient;

/**
 * Rust -> Java callback bridge. All methods are public static and must be safe to
 * call before initialization or after the host context is gone. M0 stubs return
 * empty/failed defaults; real terminal/files UI wiring lands in later milestones.
 */
public final class AgentHostBridge {

    private static final String TAG = "AgentHostBridge";

    private static Context sContext;

    private static PowerManager.WakeLock sWakeLock;

    private static int sWakeLockRefCount = 0;

    private AgentHostBridge() {
    }

    public static synchronized void init(Context context) {
        sContext = context != null ? context.getApplicationContext() : null;
    }

    public static String terminalListSessionsJson() {
        return "[]";
    }

    public static String terminalCreateSession(String cwd, String cmd) {
        return "{}";
    }

    public static boolean terminalSendText(String id, String text) {
        return false;
    }

    public static String terminalGetScreenText(String id, int maxChars) {
        return "";
    }

    public static boolean terminalCloseSession(String id) {
        return false;
    }

    public static String browserCall(String method, String argsJson) {
        return BrowserBridgeClient.get().call(method, argsJson);
    }

    public static void browserCallAsync(String method, String argsJson, String callbackId) {
        Log.i(TAG, "browserCallAsync deferred: method=" + method + ", callbackId=" + callbackId);
    }

    public static boolean browserIsReady() {
        return BrowserBridgeClient.get().isBound();
    }

    public static void filesUiShow(String path, boolean focus) {
        Log.i(TAG, "filesUiShow deferred: path=" + path + ", focus=" + focus);
    }

    public static void filesUiNotify(String text) {
        Log.i(TAG, "filesUiNotify deferred: " + text);
    }

    public static void appNotify(String text, String level) {
        Log.i(TAG, "appNotify deferred: level=" + level + ", text=" + text);
    }

    public static synchronized void acquireWakeLock() {
        if (sContext == null) {
            return;
        }
        try {
            PowerManager powerManager =
                (PowerManager) sContext.getSystemService(Context.POWER_SERVICE);
            if (powerManager == null) {
                return;
            }
            if (sWakeLock == null) {
                sWakeLock = powerManager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "termux:agent");
            }
            if (sWakeLockRefCount == 0) {
                sWakeLock.acquire();
            }
            sWakeLockRefCount++;
        } catch (Exception e) {
            Log.w(TAG, "acquireWakeLock failed: " + e.getMessage());
        }
    }

    public static synchronized void releaseWakeLock() {
        if (sWakeLock == null) {
            return;
        }
        try {
            if (sWakeLockRefCount > 0) {
                sWakeLockRefCount--;
            }
            if (sWakeLockRefCount == 0 && sWakeLock.isHeld()) {
                sWakeLock.release();
            }
        } catch (Exception e) {
            Log.w(TAG, "releaseWakeLock failed: " + e.getMessage());
        }
    }
}
