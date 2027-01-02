package com.termux.app.agent;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

import androidx.core.app.NotificationCompat;

import com.termux.BuildConfig;
import com.termux.R;
import com.termux.app.browser.BrowserBridgeClient;
import com.termux.shared.termux.TermuxConstants;
import com.termux.shell.ShellHost;

import org.json.JSONObject;

import java.io.File;

/**
 * Host service for the agent runtime. Started only after bootstrap has finished
 * ({@code $PREFIX/bin/bash} exists). The native library is loaded and started in
 * {@link #onCreate}; all failures are logged and never crash the app.
 */
public class AgentHostService extends Service {

    private static final String TAG = "AgentHostService";

    private static final String CHANNEL_ID = "agent_host";

    private static final int NOTIFICATION_ID = 1001;

    private boolean mNativeStarted = false;

    /**
     * Start the service if the Termux bootstrap has finished. Before that, returns
     * without touching {@code $PREFIX} and without starting anything.
     */
    public static void ensureStarted(Context context) {
        if (context == null) {
            return;
        }
        File bash = new File(TermuxConstants.TERMUX_PREFIX_DIR_PATH, "bin/bash");
        if (!bash.exists()) {
            Log.i(TAG, "ensureStarted: bootstrap not finished, bash missing, skip");
            return;
        }
        try {
            Context appContext = context.getApplicationContext();
            appContext.startService(new Intent(appContext, AgentHostService.class));
        } catch (Exception e) {
            Log.w(TAG, "ensureStarted failed: " + e.getMessage());
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();

        File bash = new File(TermuxConstants.TERMUX_PREFIX_DIR_PATH, "bin/bash");
        if (!bash.exists()) {
            Log.w(TAG, "onCreate: bash missing, stopSelf");
            stopSelf();
            return;
        }

        NotificationManager notificationManager =
            (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel = new NotificationChannel(CHANNEL_ID, "Agent Host",
                NotificationManager.IMPORTANCE_LOW);
            if (notificationManager != null) {
                notificationManager.createNotificationChannel(channel);
            }
        }

        Notification notification = new NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("Termux Agent")
            .setContentText("Agent host running")
            .setSmallIcon(R.mipmap.ic_launcher)
            .build();
        startForeground(NOTIFICATION_ID, notification);

        AgentHostBridge.init(getApplicationContext());
        BrowserBridgeClient.init(getApplicationContext());

        String configJson = buildConfigJson();
        if (AgentNativeBridge.isAvailable()) {
            try {
                boolean ok = AgentNativeBridge.nativeStart(configJson);
                if (ok) {
                    mNativeStarted = true;
                    Log.i(TAG, "nativeStart=true");
                    ShellHost.setEnvironmentReady(true, "就绪");
                } else {
                    Log.w(TAG, "nativeStart=false");
                    ShellHost.setEnvironmentReady(false, "内核装配失败");
                }
            } catch (Throwable t) {
                Log.w(TAG, "nativeStart threw: " + t.getMessage());
                ShellHost.setEnvironmentReady(false, "内核装配失败");
            }
        } else {
            Log.w(TAG, "nativeStart=false: native library not loaded");
            ShellHost.setEnvironmentReady(false, "内核装配失败");
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        super.onDestroy();
        if (mNativeStarted) {
            try {
                AgentNativeBridge.nativeShutdown();
            } catch (Throwable t) {
                Log.w(TAG, "nativeShutdown threw: " + t.getMessage());
            }
            mNativeStarted = false;
        }
        AgentHostBridge.releaseWakeLock();
        Log.i(TAG, "onDestroy");
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private String buildConfigJson() {
        try {
            JSONObject json = new JSONObject();
            json.put("homeDir", TermuxConstants.TERMUX_HOME_DIR_PATH);
            json.put("prefixDir", TermuxConstants.TERMUX_PREFIX_DIR_PATH);
            json.put("cacheDir", getCacheDir().getAbsolutePath());
            json.put("filesDir", getFilesDir().getAbsolutePath());
            json.put("skillsDir", TermuxConstants.TERMUX_HOME_DIR_PATH + "/.pi-agent/skills");
            json.put("versionName", BuildConfig.VERSION_NAME);
            json.put("debug", BuildConfig.DEBUG);
            return json.toString();
        } catch (Exception e) {
            Log.w(TAG, "buildConfigJson failed: " + e.getMessage());
            return "{}";
        }
    }
}
