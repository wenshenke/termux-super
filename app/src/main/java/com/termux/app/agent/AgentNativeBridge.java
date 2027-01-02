package com.termux.app.agent;

import android.util.Log;

/**
 * JNI bridge to the agent native library ({@code libtermux_agent.so}).
 * <p>
 * Class/package/method names are fixed by the JNI symbol contract:
 * {@code Java_com_termux_app_agent_AgentNativeBridge_*}.
 */
public final class AgentNativeBridge {

    private static final String TAG = "AgentNativeBridge";

    private static boolean sLoaded = false;

    static {
        try {
            System.loadLibrary("termux_agent");
            sLoaded = true;
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "loadLibrary termux_agent failed: " + e.getMessage());
        }
    }

    private AgentNativeBridge() {
    }

    public static boolean isAvailable() {
        return sLoaded;
    }

    public static native boolean nativeStart(String configJson);

    public static native String nativeSendCommand(String commandJson);

    public static native String nativeNextEvent(long timeoutMs);

    public static native void nativeShutdown();
}
