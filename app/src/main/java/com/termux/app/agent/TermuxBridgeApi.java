package com.termux.app.agent;

import android.os.Handler;
import android.os.Looper;

import com.termux.app.TermuxService;
import com.termux.shared.termux.shell.command.runner.terminal.TermuxSession;
import com.termux.terminal.TerminalEmulator;
import com.termux.terminal.TerminalSession;

import org.json.JSONArray;
import org.json.JSONObject;

import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * 供 Rust TerminalBridge 通过 JNI 调用的终端会话静态桥接（冻结契约 G）。
 * <p>
 * 所有方法为静态方法，由主进程 {@link TermuxService} attach 后生效。
 * sessionId 直接使用 {@link TerminalSession#mHandle}（UUID，进程内稳定）。
 * <p>
 * 本类不做终端业务逻辑，只对原版 {@link TermuxService} / {@link TerminalSession}
 * 做只读访问与有限操作转发。
 */
public final class TermuxBridgeApi {

    private static final long MAIN_THREAD_WAIT_MS = 1000L;

    private static volatile TermuxService sService;
    private static volatile String sForegroundSessionId;
    private static final Handler MAIN_HANDLER = new Handler(Looper.getMainLooper());

    private TermuxBridgeApi() {
    }

    /** 绑定 {@link TermuxService}（在其 onCreate 调用）。 */
    public static void attachService(TermuxService service) {
        sService = service;
    }

    /** 解绑 {@link TermuxService}（在其 onDestroy 调用）。 */
    public static void detachService(TermuxService service) {
        if (sService == service) {
            sService = null;
        }
    }

    /** 桥接是否就绪（服务已附着）。 */
    public static boolean isReady() {
        return sService != null;
    }

    /**
     * 由 {@code TermuxActivity} 更新当前前台会话句柄。
     *
     * @param sessionId 前台会话句柄；无前台会话传 {@code null}
     */
    public static void setForegroundSession(String sessionId) {
        sForegroundSessionId = sessionId;
    }

    /** 当前前台会话句柄；未知返回 {@code null}。 */
    public static String currentForegroundSessionId() {
        return sForegroundSessionId;
    }

    /**
     * 列出全部终端会话。
     *
     * @return JSON 数组字符串：[{@code sessionId, cwd, pid, running, title, isForeground}]
     */
    public static String listSessionsJson() {
        TermuxService service = sService;
        JSONArray array = new JSONArray();
        if (service == null) return array.toString();

        List<TermuxSession> sessions = service.getTermuxSessions();
        if (sessions == null) return array.toString();

        String foreground = sForegroundSessionId;
        for (TermuxSession wrapper : sessions) {
            TerminalSession session = wrapper == null ? null : wrapper.getTerminalSession();
            if (session == null) continue;
            JSONObject item = new JSONObject();
            try {
                item.put("sessionId", session.mHandle);
                item.put("cwd", session.getCwd());
                item.put("pid", session.getPid());
                item.put("running", session.isRunning());
                item.put("title", session.getTitle());
                item.put("isForeground", session.mHandle.equals(foreground));
            } catch (Exception ignored) {
            }
            array.put(item);
        }
        return array.toString();
    }

    /**
     * 新建终端会话。
     *
     * @param cwd         工作目录；为空使用 Termux 家目录
     * @param commandOrNull 启动命令；{@code null} 或空串时启动交互登录 shell
     * @return {@code {"sessionId":"..."}}；失败返回 {@code null}
     */
    public static String createSession(String cwd, String commandOrNull) {
        TermuxService service = sService;
        if (service == null) return null;

        String workingDirectory = cwd;
        if (workingDirectory == null || workingDirectory.isEmpty()) {
            workingDirectory = com.termux.shared.termux.TermuxConstants.TERMUX_HOME_DIR_PATH;
        }

        String[] arguments = null;
        if (commandOrNull != null && !commandOrNull.isEmpty()) {
            arguments = new String[]{"-c", commandOrNull};
        }

        TermuxSession wrapper = service.createTermuxSession(null, arguments, null,
            workingDirectory, false, null);
        if (wrapper == null) return null;
        TerminalSession session = wrapper.getTerminalSession();
        if (session == null) return null;

        JSONObject result = new JSONObject();
        try {
            result.put("sessionId", session.mHandle);
        } catch (Exception ignored) {
        }
        return result.toString();
    }

    /**
     * 向指定会话标准输入写入文本。
     *
     * @param sessionId 会话句柄
     * @param text      UTF-8 文本
     * @return 是否写入成功（会话存在即视为成功）
     */
    public static boolean sendText(String sessionId, String text) {
        TerminalSession session = findSession(sessionId);
        if (session == null || text == null) return false;
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        session.write(bytes, 0, bytes.length);
        return true;
    }

    /**
     * 读取终端屏幕（含回滚尾部）文本。
     *
     * @param sessionId 会话句柄
     * @param maxChars  最大字符数；{@code <=0} 表示不限制
     * @return 屏幕文本；会话不存在返回 {@code null}
     */
    public static String getSessionText(String sessionId, int maxChars) {
        final TerminalSession session = findSession(sessionId);
        if (session == null) return null;

        final String[] result = new String[1];
        if (Looper.myLooper() == Looper.getMainLooper()) {
            result[0] = readScreenText(session, maxChars);
        } else {
            final CountDownLatch latch = new CountDownLatch(1);
            MAIN_HANDLER.post(() -> {
                try {
                    result[0] = readScreenText(session, maxChars);
                } finally {
                    latch.countDown();
                }
            });
            try {
                latch.await(MAIN_THREAD_WAIT_MS, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return null;
            }
        }
        return result[0];
    }

    /**
     * 结束指定会话。
     *
     * @param sessionId 会话句柄
     * @return 会话是否存在并被结束
     */
    public static boolean closeSession(String sessionId) {
        TermuxService service = sService;
        TerminalSession session = findSession(sessionId);
        if (service == null || session == null) return false;
        service.removeTermuxSession(session);
        return true;
    }

    /** 按句柄查找会话；不存在返回 {@code null}。 */
    private static TerminalSession findSession(String sessionId) {
        TermuxService service = sService;
        if (service == null || sessionId == null || sessionId.isEmpty()) return null;
        return service.getTerminalSessionForHandle(sessionId);
    }

    /** 在主线程读取缓冲文本。 */
    private static String readScreenText(TerminalSession session, int maxChars) {
        TerminalEmulator emulator = session.getEmulator();
        if (emulator == null) return null;

        String text = emulator.getScreen().getTranscriptTextWithFullLinesJoined();
        if (text == null) text = "";
        if (maxChars > 0 && text.length() > maxChars) {
            text = text.substring(text.length() - maxChars);
        }
        return text;
    }
}
