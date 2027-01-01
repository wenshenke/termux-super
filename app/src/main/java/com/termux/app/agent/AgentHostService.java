package com.termux.app.agent;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.IBinder;

import androidx.core.app.NotificationCompat;

import com.termux.R;

/**
 * Agent 宿主前台服务（冻结契约 E）。
 * <p>
 * 由 Rust 层（android-shell）在 Agent 进入运行状态时通过 {@link #start(Context)} 拉起，
 * 任务结束后通过 {@link #stop(Context)} 停止。本层不自动启动，也不持有业务逻辑。
 * <p>
 * 注意：Manifest 中本服务 <b>不声明</b> {@code foregroundServiceType} 属性
 * （compileSdk 30 下不引入新枚举，与原版 {@code TermuxService} 保持一致）。
 */
public final class AgentHostService extends Service {

    /** 通知渠道 ID（IMPORTANCE_LOW）。 */
    public static final String CHANNEL_ID = "termux_super_agent";
    private static final int NOTIFICATION_ID = 41001;
    private static final String LOG_TAG = "TermuxAgent";

    @Override
    public void onCreate() {
        super.onCreate();
        createNotificationChannel();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        startForeground(NOTIFICATION_ID, buildNotification());
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        stopForeground(true);
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        NotificationManager manager = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (manager == null) return;
        NotificationChannel channel = new NotificationChannel(CHANNEL_ID,
            getString(R.string.agent_notification_channel_name), NotificationManager.IMPORTANCE_LOW);
        channel.setDescription(getString(R.string.agent_notification_channel_desc));
        channel.setShowBadge(false);
        manager.createNotificationChannel(channel);
    }

    private Notification buildNotification() {
        return new NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_agent_notification)
            .setContentTitle(getString(R.string.agent_notification_title))
            .setContentText(getString(R.string.agent_notification_text))
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setOngoing(true)
            .build();
    }

    /** 拉起（或重启）Agent 宿主前台服务。 */
    public static void start(Context context) {
        if (context == null) return;
        Intent intent = new Intent(context, AgentHostService.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            context.startForegroundService(intent);
        } else {
            context.startService(intent);
        }
    }

    /** 停止 Agent 宿主前台服务。 */
    public static void stop(Context context) {
        if (context == null) return;
        context.stopService(new Intent(context, AgentHostService.class));
    }
}
