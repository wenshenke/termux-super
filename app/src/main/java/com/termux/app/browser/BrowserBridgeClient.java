package com.termux.app.browser;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.IBinder;
import android.os.RemoteException;
import android.util.Log;

/**
 * Main-process client for the {@code :browser} bridge. Holds only the application
 * context after {@link #init(Context)}; the browser service is bound lazily on the
 * first real {@link #call(String, String)}. Calls never block waiting for connection.
 */
public final class BrowserBridgeClient {

    private static final String TAG = "BrowserBridgeClient";

    private static BrowserBridgeClient sInstance;

    private final Object mLock = new Object();

    private Context mAppContext;

    private IBrowserBridge mBridge;

    private boolean mBound = false;

    private final ServiceConnection mConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            synchronized (mLock) {
                mBridge = IBrowserBridge.Stub.asInterface(service);
                mBound = true;
            }
            Log.i(TAG, "onServiceConnected");
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            synchronized (mLock) {
                mBridge = null;
                mBound = false;
            }
            Log.i(TAG, "onServiceDisconnected");
        }
    };

    private BrowserBridgeClient() {
    }

    public static synchronized BrowserBridgeClient get() {
        if (sInstance == null) {
            sInstance = new BrowserBridgeClient();
        }
        return sInstance;
    }

    public static void init(Context context) {
        get().initInternal(context);
    }

    private void initInternal(Context context) {
        synchronized (mLock) {
            mAppContext = context != null ? context.getApplicationContext() : null;
        }
    }

    public boolean isBound() {
        synchronized (mLock) {
            return mBound;
        }
    }

    public String call(String method, String argsJson) {
        IBrowserBridge bridge = ensureBound();
        if (bridge == null) {
            return "{\"ok\":false,\"error\":\"browser_service_not_connected\"}";
        }
        try {
            return bridge.call(method, argsJson);
        } catch (RemoteException e) {
            Log.w(TAG, "call failed: " + e.getMessage());
            synchronized (mLock) {
                mBridge = null;
                mBound = false;
            }
            return "{\"ok\":false,\"error\":\"browser_service_caller_failed\"}";
        }
    }

    private IBrowserBridge ensureBound() {
        synchronized (mLock) {
            if (mBound && mBridge != null) {
                return mBridge;
            }
            if (mAppContext == null) {
                return null;
            }
            try {
                Intent intent = new Intent(mAppContext, BrowserService.class);
                boolean ok = mAppContext.bindService(intent, mConnection, Context.BIND_AUTO_CREATE);
                if (!ok) {
                    Log.w(TAG, "bindService returned false");
                }
            } catch (Exception e) {
                Log.w(TAG, "bindService failed: " + e.getMessage());
            }
            return mBridge;
        }
    }
}
