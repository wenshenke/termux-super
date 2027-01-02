package com.termux.app.browser;

import android.app.Service;
import android.content.Intent;
import android.os.IBinder;
import android.util.Log;

/**
 * Browser host service running in the {@code :browser} process. M0 exposes only the
 * AIDL bridge stub; no WebView is created yet.
 */
public class BrowserService extends Service {

    private static final String TAG = "BrowserService";

    private IBrowserEventCallback mEventCallback;

    private final IBrowserBridge.Stub mBinder = new IBrowserBridge.Stub() {
        @Override
        public String call(String method, String argsJson) {
            if ("ping".equals(method)) {
                return "{\"ok\":true,\"service\":\"browser\"}";
            }
            Log.i(TAG, "call unsupported method: " + method);
            return "{\"ok\":false,\"error\":\"unsupported_method\"}";
        }

        @Override
        public void registerCallback(IBrowserEventCallback cb) {
            mEventCallback = cb;
            Log.i(TAG, "registerCallback: " + (cb != null ? "registered" : "null"));
        }
    };

    @Override
    public IBinder onBind(Intent intent) {
        return mBinder;
    }
}
