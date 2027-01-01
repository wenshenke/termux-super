package com.termux.app.agent;

import android.content.Context;
import android.content.pm.PackageInfo;
import android.content.res.AssetManager;
import android.os.Handler;
import android.os.Looper;

import com.termux.shared.logger.Logger;
import com.termux.shared.termux.TermuxConstants;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Rust 运行时（{@code libtermux_agent.so}）的懒加载与初始化持有者。
 * <p>
 * 初始化在专用后台线程完成，避免阻塞冷启动；结果通过 {@link CountDownLatch} 暴露。
 * 加载失败（开发包未带 .so 或 nativeInit 返回失败）抛出带清晰中文信息的
 * {@link IllegalStateException}，不静默回退旧界面。
 */
public final class AgentRuntimeHolder {

    private static final String LOG_TAG = "TermuxAgent";
    private static final String LIBRARY_NAME = "termux_agent";

    /** 主进程模式：完整 Agent 运行时。 */
    public static final int MODE_MAIN = 0;
    /** :browser 进程模式：仅初始化 UI 渲染层。 */
    public static final int MODE_BROWSER_UI = 1;

    private static final Object LOCK = new Object();
    private static final CountDownLatch INIT_LATCH = new CountDownLatch(1);
    private static final AtomicReference<Throwable> INIT_ERROR = new AtomicReference<>();
    private static volatile boolean sInitialized = false;
    private static volatile Integer sMode;
    private static volatile Context sApplicationContext;

    private AgentRuntimeHolder() {
    }

    /**
     * 主进程入口：在后台线程加载库并初始化完整运行时。
     * 可重复调用，只有第一次会真正执行。
     */
    public static void initMainProcess(Context context) {
        ensureStarted(context, MODE_MAIN);
    }

    /**
     * :browser 进程入口：在后台线程加载库并仅初始化渲染层。
     * 可重复调用，只有第一次会真正执行。
     */
    public static void initBrowserUiProcess(Context context) {
        ensureStarted(context, MODE_BROWSER_UI);
    }

    private static void ensureStarted(final Context context, final int mode) {
        synchronized (LOCK) {
            if (sApplicationContext != null) {
                return;
            }
            sApplicationContext = context == null ? null : context.getApplicationContext();
            sMode = mode;
            Thread initThread = new Thread(() -> doInit(sApplicationContext, mode), "agent-rust-init");
            initThread.setDaemon(true);
            initThread.start();
        }
    }

    private static void doInit(Context context, int mode) {
        try {
            if (context == null) {
                throw new IllegalStateException("初始化失败：缺少应用上下文。");
            }

            AgentNativeBridge.setApplicationContext(context);

            if (mode == MODE_MAIN) {
                unpackSkillsAssets(context, context.getFilesDir().getAbsolutePath());
            }

            String filesDir = context.getFilesDir().getAbsolutePath();
            String cacheDir = context.getCacheDir().getAbsolutePath();
            String homeDir = TermuxConstants.TERMUX_HOME_DIR_PATH;
            String prefixDir = TermuxConstants.TERMUX_PREFIX_DIR_PATH;
            String nativeLibDir = context.getApplicationInfo().nativeLibraryDir;
            String versionName = resolveVersionName(context);

            System.loadLibrary(LIBRARY_NAME);

            boolean systemDark = (context.getResources().getConfiguration().uiMode
                & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES;
            AgentNativeBridge.nativeSetSystemDarkMode(systemDark);

            boolean ok = AgentNativeBridge.nativeInit(filesDir, cacheDir, homeDir, prefixDir,
                nativeLibDir, versionName, mode);
            if (!ok) {
                throw new IllegalStateException("Rust 运行时初始化失败：nativeInit 返回 false。");
            }

            sInitialized = true;
            Logger.logDebug(LOG_TAG, "Agent Rust runtime initialized, mode=" + mode);
        } catch (Throwable t) {
            INIT_ERROR.set(t);
            Logger.logStackTraceWithMessage(LOG_TAG, "Agent Rust runtime init failed", t);
        } finally {
            INIT_LATCH.countDown();
        }
    }

    private static String resolveVersionName(Context context) {
        try {
            PackageInfo packageInfo = context.getPackageManager()
                .getPackageInfo(context.getPackageName(), 0);
            return packageInfo.versionName != null ? packageInfo.versionName : "";
        } catch (Throwable t) {
            return "";
        }
    }

    /**
     * 把 assets 下的 {@code agent-skills/} 递归解压到 {@code filesDir/skills/}。
     * 资产缺失或解压失败时静默跳过，不阻塞初始化。
     */
    private static void unpackSkillsAssets(Context context, String filesDir) {
        try {
            AssetManager assets = context.getAssets();
            File outRoot = new File(filesDir, "skills");
            copyAssetTree(assets, "agent-skills", outRoot);
        } catch (Throwable t) {
            Logger.logDebug(LOG_TAG, "skip agent-skills assets: " + t.getMessage());
        }
    }

    private static void copyAssetTree(AssetManager assets, String assetPath, File outDir) throws IOException {
        String[] entries = assets.list(assetPath);
        if (entries == null) {
            return;
        }
        if (!outDir.exists() && !outDir.mkdirs()) {
            return;
        }
        for (String entry : entries) {
            String childAsset = assetPath.isEmpty() ? entry : assetPath + "/" + entry;
            File childOut = new File(outDir, entry);
            String[] children = assets.list(childAsset);
            if (children != null && children.length > 0) {
                copyAssetTree(assets, childAsset, childOut);
            } else {
                if (childOut.exists() && childOut.length() > 0) {
                    continue;
                }
                try (InputStream in = assets.open(childAsset);
                     FileOutputStream out = new FileOutputStream(childOut)) {
                    byte[] buffer = new byte[8192];
                    int read;
                    while ((read = in.read(buffer)) > 0) {
                        out.write(buffer, 0, read);
                    }
                }
            }
        }
    }

    /**
     * 阻塞等待初始化完成。
     *
     * @param timeoutMs 超时毫秒
     * @return {@code true} 表示初始化成功
     */
    public static boolean awaitInitialized(long timeoutMs) {
        try {
            return INIT_LATCH.await(timeoutMs, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    /** 初始化是否已成功完成（不阻塞）。 */
    public static boolean isInitialized() {
        return sInitialized;
    }

    /** 初始化失败时的错误信息；成功或尚未完成时为 {@code null}。 */
    public static String getInitErrorMessage() {
        Throwable t = INIT_ERROR.get();
        if (t == null) return null;
        String message = t.getMessage();
        return message != null ? message : t.getClass().getSimpleName();
    }

    /** 取得初始化所在模式（主进程 / browser UI）。 */
    public static Integer getMode() {
        return sMode;
    }

    /** 取得 Application 上下文。 */
    public static Context getApplicationContext() {
        return sApplicationContext;
    }

    /**
     * 在主线程安全地等待初始化（用于 Activity 启动场景），超时后回调结果。
     *
     * @param timeoutMs 超时毫秒
     * @param callback  主线程回调，参数为是否初始化成功
     */
    public static void awaitOnMainThread(long timeoutMs, final InitCallback callback) {
        new Handler(Looper.getMainLooper()).post(() -> {
            boolean ready = awaitInitialized(timeoutMs);
            callback.onReady(ready && sInitialized, getInitErrorMessage());
        });
    }

    /** 初始化结果回调（主线程）。 */
    public interface InitCallback {
        /**
         * @param success 是否初始化成功
         * @param errorMessage 失败信息，成功时为 {@code null}
         */
        void onReady(boolean success, String errorMessage);
    }
}
