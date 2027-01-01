package com.termux.app.browser;

import android.app.Service;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.os.Debug;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.webkit.WebChromeClient;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import com.termux.shared.logger.Logger;
import com.termux.shared.termux.TermuxConstants;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/**
 * {@code :browser} 进程内的 WebView 宿主服务（冻结契约 F）。
 * <p>
 * 持有 WebView 标签池、方法分发、事件回调、闲置回收与快照持久化。
 * 所有 WebView 操作都在主线程执行；普通 Binder {@link #call} 在 binder 线程把任务
 * 投递到主线程后阻塞等待结果，`act` 批量序列在专用执行线程顺序跑、步骤内再跳转主线程。
 * <p>
 * 限制：后台无可见 Window 时 WebView 的 GPU 渲染 / {@code draw(Canvas)} 可能不可用，
 * 截图在视图尺寸为 0 或绘制失败时返回 {@code webview_error}。
 */
public final class BrowserService extends Service {

    private static final String LOG_TAG = "TermuxBrowser";

    private static final long DEFAULT_TIMEOUT_MS = 10_000L;
    private static final long LONG_TIMEOUT_MS = 30_000L;
    private static final int MAX_PACKET_BYTES = 512 * 1024;
    private static final int PREVIEW_CHARS = 4096;

    private static final String DIR_SHOTS = TermuxConstants.TERMUX_TMP_PREFIX_DIR_PATH + "/browser-shots";
    private static final String DIR_OUT = TermuxConstants.TERMUX_TMP_PREFIX_DIR_PATH + "/browser-out";

    private final Handler mMainHandler = new Handler(Looper.getMainLooper());
    private final Map<String, BrowserTab> mTabs = new HashMap<>();
    private final IBrowserBridge.Stub mBridge = new BridgeStub();

    private static volatile BrowserService sInstance;

    private FrameLayout mOffscreenContainer;
    private IBrowserBridgeCallback mCallback;
    private volatile String mActiveTabId;
    private volatile boolean mForegroundAttached = false;
    private volatile boolean mWebContentsDebugging = true;
    private volatile int mIdleTimeoutMinutes = 10;
    private volatile String mCustomUserAgent = "";
    private final Runnable mIdleRunnable = this::handleIdleTimeout;
    private final ExecutorService mActExecutor = Executors.newSingleThreadExecutor();

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        mOffscreenContainer = new FrameLayout(this);
        // :browser 进程创建任何 WebView 之前先隔离数据目录（API 28+）。
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) {
            WebView.setDataDirectorySuffix("browser");
        }
        applyWebContentsDebugging();
        restoreSnapshot();
        Logger.logDebug(LOG_TAG, "BrowserService created in process " + Process.myPid());
    }

    @Override
    public IBinder onBind(Intent intent) {
        return mBridge;
    }

    /** 同进程取当前服务实例；未创建返回 {@code null}。 */
    public static BrowserService getInstance() {
        return sInstance;
    }

    /** 取当前活动标签。 */
    public BrowserTab getActiveTab() {
        return activeTab();
    }

    /**
     * 把指定标签的 WebView 搬到给定容器（前台 Activity 使用）。
     *
     * @param tabId 标签 ID；为空则取活动标签
     * @param url   无标签时要打开的 URL；可空
     * @param container 目标容器
     * @return 标签实例
     */
    public BrowserTab attachTab(String tabId, String url, ViewGroup container) {
        BrowserTab tab = null;
        if (tabId != null && !tabId.isEmpty()) {
            tab = mTabs.get(tabId);
        }
        if (tab == null) {
            tab = activeTab();
        }
        if (tab == null) {
            tab = createTab(url == null ? "about:blank" : url);
        }
        moveView(tab.webView, container);
        return tab;
    }

    /** 把标签的 WebView 从容器摘回离屏容器。 */
    public void detachTab(BrowserTab tab, ViewGroup container) {
        if (tab == null) return;
        if (container != null) container.removeView(tab.webView);
        mOffscreenContainer.addView(tab.webView, new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
    }

    private void moveView(WebView webView, ViewGroup container) {
        if (webView.getParent() instanceof ViewGroup) {
            ((ViewGroup) webView.getParent()).removeView(webView);
        }
        container.addView(webView, new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
    }

    /** 同进程（BrowserActivity）取桥接实例。 */
    public IBrowserBridge getBridge() {
        return mBridge;
    }

    // ======================================================================
    // 对外方法分发
    // ======================================================================

    private String dispatch(String method, String argsJson) {
        JSONObject args;
        try {
            args = argsJson == null || argsJson.isEmpty() ? new JSONObject() : new JSONObject(argsJson);
        } catch (Exception e) {
            return errorJson("bad_args", "参数 JSON 解析失败", e.getMessage());
        }

        try {
            switch (method == null ? "" : method) {
                case "open":
                    return cmdOpen(args);
                case "tabs_list":
                    return cmdTabsList();
                case "tabs_switch":
                    return cmdTabsSwitch(args);
                case "tabs_close":
                    return cmdTabsClose(args);
                case "tab_action":
                    return cmdTabAction(args);
                case "eval":
                    return cmdEval(args);
                case "snapshot":
                    return cmdSnapshot(args);
                case "act":
                    return cmdAct(args);
                case "screenshot":
                    return cmdScreenshot(args);
                case "console_logs":
                    return cmdConsoleLogs(args);
                case "set_settings":
                    return cmdSetSettings(args);
                case "shutdown":
                    cmdShutdown();
                    return okData(new JSONObject());
                case "process_stats":
                    return cmdProcessStats();
                default:
                    return errorJson("bad_args", "未知方法: " + method, null);
            }
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "browser method failed: " + method, t);
            return errorJson("internal", "内部错误", t.getMessage());
        }
    }

    // ----------------------------------------------------------------------
    // 标签操作
    // ----------------------------------------------------------------------

    private String cmdOpen(JSONObject args) {
        String url = args.optString("url", "about:blank");
        boolean newTab = args.optBoolean("newTab", true);
        BrowserTab tab;
        if (!newTab && mActiveTabId != null) {
            tab = mTabs.get(mActiveTabId);
        } else {
            tab = null;
        }
        if (tab == null) {
            tab = createTab(url);
        } else {
            tab.url = url;
            tab.webView.loadUrl(url);
            mActiveTabId = tab.tabId;
        }
        JSONObject data = new JSONObject();
        try {
            data.put("tabId", tab.tabId);
        } catch (Exception ignored) {
        }
        emitEvent("tab_created", tab);
        return okData(data);
    }

    private BrowserTab createTab(String url) {
        return createTabWithId(UUID.randomUUID().toString(), url);
    }

    private BrowserTab createTabWithId(String tabId, String url) {
        WebView webView = createConfiguredWebView();
        BrowserTab tab = new BrowserTab(tabId, webView, url);
        attachWebView(tab);
        webView.loadUrl(url);
        mTabs.put(tab.tabId, tab);
        mActiveTabId = tab.tabId;
        return tab;
    }

    /** 启动时恢复上次闲置销毁前保存的标签快照（仅后台重建，不拉起界面）。 */
    private void restoreSnapshot() {
        try {
            File dir = new File(getFilesDir(), "browser");
            File snapshot = new File(dir, "tabs_snapshot.json");
            if (!snapshot.exists()) return;
            FileInputStream fis = new FileInputStream(snapshot);
            byte[] bytes = new byte[(int) snapshot.length()];
            int read = 0;
            while (read < bytes.length) {
                int n = fis.read(bytes, read, bytes.length - read);
                if (n < 0) break;
                read += n;
            }
            fis.close();
            JSONArray array = new JSONArray(new String(bytes, 0, read, "UTF-8"));
            for (int i = 0; i < array.length(); i++) {
                JSONObject item = array.optJSONObject(i);
                if (item == null) continue;
                String tabId = item.optString("tabId", "");
                String url = item.optString("url", "about:blank");
                if (tabId.isEmpty()) continue;
                BrowserTab tab = createTabWithId(tabId, url);
                if (item.has("title")) {
                    tab.title = item.optString("title", "");
                }
            }
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "restore browser snapshot failed", t);
        }
    }

    private String cmdTabsList() {
        JSONArray tabs = new JSONArray();
        for (BrowserTab tab : mTabs.values()) {
            JSONObject item = new JSONObject();
            try {
                item.put("id", tab.tabId);
                item.put("url", tab.url);
                item.put("title", tab.title);
                item.put("domain", tab.domain);
                item.put("screenshotPath", tab.screenshotPath);
                item.put("agentActive", tab.agentActive);
                item.put("loading", tab.loading);
                item.put("createdAt", tab.createdAt);
            } catch (Exception ignored) {
            }
            tabs.put(item);
        }
        JSONObject process = new JSONObject();
        try {
            process.put("alive", true);
            process.put("pid", Process.myPid());
            process.put("pssKb", readPssKb());
        } catch (Throwable ignored) {
        }
        JSONObject data = new JSONObject();
        try {
            data.put("tabs", tabs);
            data.put("process", process);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdTabsSwitch(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        mActiveTabId = tab.tabId;
        emitEvent("tab_activated", tab);
        return okData(new JSONObject());
    }

    private String cmdTabsClose(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        destroyTab(tab);
        mTabs.remove(tab.tabId);
        if (tab.tabId.equals(mActiveTabId)) {
            mActiveTabId = mTabs.isEmpty() ? null : mTabs.keySet().iterator().next();
        }
        JSONObject data = new JSONObject();
        try {
            data.put("ok", true);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdTabAction(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        String action = args.optString("action", "");
        switch (action) {
            case "back":
                if (tab.webView.canGoBack()) tab.webView.goBack();
                break;
            case "forward":
                if (tab.webView.canGoForward()) tab.webView.goForward();
                break;
            case "reload":
                tab.webView.reload();
                break;
            case "stop":
                tab.webView.stopLoading();
                break;
            case "load":
                String url = args.optString("url", "");
                if (!url.isEmpty()) {
                    tab.url = url;
                    tab.webView.loadUrl(url);
                }
                break;
            default:
                return errorJson("bad_args", "未知 tab_action: " + action, null);
        }
        JSONObject data = new JSONObject();
        try {
            data.put("ok", true);
            data.put("canGoBack", tab.webView.canGoBack());
            data.put("canGoForward", tab.webView.canGoForward());
            data.put("url", tab.webView.getUrl() != null ? tab.webView.getUrl() : tab.url);
            data.put("title", tab.webView.getTitle() != null ? tab.webView.getTitle() : tab.title);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    // ----------------------------------------------------------------------
    // JS 执行 / 快照 / 自动化
    // ----------------------------------------------------------------------

    private String cmdEval(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        String script = args.optString("script", "");
        if (script.isEmpty()) return errorJson("bad_args", "缺少 script", null);
        boolean awaitPromise = args.optBoolean("awaitPromise", true);
        markAgentActive(tab, true);
        EvalResult result = evaluateScript(tab, script, awaitPromise);
        markAgentActive(tab, false);

        JSONObject data = new JSONObject();
        try {
            data.put("value", result.value);
            if (result.truncated) {
                data.put("truncated", true);
                data.put("preview", result.preview);
                data.put("fullOutputPath", result.fullOutputPath);
            }
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdSnapshot(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        int maxChars = args.optInt("maxChars", 24000);
        markAgentActive(tab, true);
        String js = "(function(){ try { var t=(document.body&&(document.body.innerText||document.body.textContent))||'';"
            + "return JSON.stringify({title:document.title||'',url:location.href||'',text:t});"
            + "} catch(e){ return JSON.stringify({title:'',url:location.href||'',text:'',error:String(e)}); } })()";
        EvalResult result = evaluateScript(tab, js, false);
        markAgentActive(tab, false);

        String text = result.value == null ? "" : String.valueOf(result.value);
        String title = tab.title;
        String url = tab.url;
        try {
            JSONObject parsed = new JSONObject(text);
            title = parsed.optString("title", title != null ? title : "");
            url = parsed.optString("url", url != null ? url : "");
            text = parsed.optString("text", text);
        } catch (Exception ignored) {
        }
        if (maxChars > 0 && text.length() > maxChars) {
            text = text.substring(0, maxChars);
        }

        JSONObject data = new JSONObject();
        try {
            data.put("text", text);
            data.put("title", title);
            data.put("url", url);
        } catch (Exception ignored) {
        }
        return okData(maybeTruncate(data, "text"));
    }

    private String cmdAct(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        JSONArray actions = args.optJSONArray("actions");
        if (actions == null) actions = new JSONArray();
        long perStepTimeoutMs = args.optLong("timeoutMsPerStep", DEFAULT_TIMEOUT_MS);
        final long stepTimeout = perStepTimeoutMs <= 0 ? DEFAULT_TIMEOUT_MS : perStepTimeoutMs;

        final JSONArray actSteps = actions;
        markAgentActive(tab, true);
        final JSONArray results = new JSONArray();
        final int[] errorStep = {-1};
        final String[] errorMessage = {null};
        final boolean[] failed = {false};

        try {
            mActExecutor.submit(() -> {
                for (int i = 0; i < actSteps.length(); i++) {
                    JSONObject step = actSteps.optJSONObject(i);
                    String stepAction = step == null ? "" : step.optString("action", step.optString("type", ""));
                    String stepJson;
                    try {
                        stepJson = step == null
                            ? "{\"ok\":false,\"error\":{\"code\":\"bad_args\",\"message\":\"空动作步骤\"}}"
                            : executeActStep(tab, step, stepTimeout);
                    } catch (Throwable t) {
                        Logger.logStackTraceWithMessage(LOG_TAG, "act step " + i + " failed", t);
                        stepJson = "{\"ok\":false,\"error\":{\"code\":\"internal\",\"message\":\""
                            + BrowserStepCodec.escape(t.getMessage()) + "\"}}";
                    }
                    JSONObject obj = parseStepResult(stepJson);
                    boolean ok = obj == null || obj.optBoolean("ok", true);
                    JSONObject record = new JSONObject();
                    try {
                        record.put("stepIndex", i);
                        record.put("action", stepAction);
                        record.put("success", ok);
                        if (!ok) {
                            JSONObject err = obj == null ? null : obj.optJSONObject("error");
                            String message = err != null ? err.optString("message", "步骤失败") : "步骤失败";
                            record.put("message", message);
                            failed[0] = true;
                            errorStep[0] = i;
                            errorMessage[0] = message;
                        }
                    } catch (Exception ignored) {
                    }
                    synchronized (results) {
                        results.put(record);
                    }
                    if (!ok) {
                        break;
                    }
                }
            }).get(LONG_TIMEOUT_MS, TimeUnit.MILLISECONDS);
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "act sequence failed", t);
            failed[0] = true;
            if (errorStep[0] < 0) errorStep[0] = 0;
            if (errorMessage[0] == null) {
                errorMessage[0] = "act 执行超时或中断: " + t.getMessage();
            }
        } finally {
            markAgentActive(tab, false);
        }

        JSONObject data = new JSONObject();
        try {
            synchronized (results) {
                data.put("completedSteps", results.length());
                data.put("results", results);
            }
            data.put("page_url", tab.url);
            data.put("page_title", tab.title);
            data.put("pageUrl", tab.url);
            data.put("pageTitle", tab.title);
            if (failed[0]) {
                data.put("errorStep", errorStep[0] < 0 ? 0 : errorStep[0]);
                data.put("errorMessage", errorMessage[0]);
            }
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String executeActStep(BrowserTab tab, JSONObject step, long stepTimeout) {
        String type = step.optString("action", step.optString("type", ""));
        String js;
        switch (type) {
            case "click": {
                String selector = step.optString("selector", "");
                String text = step.optString("text", "");
                js = "(function(){var el=null;"
                    + (selector.isEmpty() ? "" : "el=document.querySelector(\"" + BrowserStepCodec.escape(selector) + "\");")
                    + (text.isEmpty() ? "" : "if(!el){var all=document.querySelectorAll('a,button,[role=button],input');"
                        + "for(var i=0;i<all.length;i++){if((all[i].textContent||'').indexOf(\"" + BrowserStepCodec.escape(text) + "\")>=0){el=all[i];break;}}}")
                    + "if(el){el.click();return JSON.stringify({ok:true});}return JSON.stringify({ok:false,error:'no_element'});})()";
                break;
            }
            case "fill": {
                String selector = step.optString("selector", "");
                String value = step.optString("value", "");
                js = "(()=>{var el=document.querySelector(\"" + BrowserStepCodec.escape(selector) + "\");if(!el)return JSON.stringify({ok:false,error:'no_element'});var setter=Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype,'value')||Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype,'value');if(setter&&setter.set){setter.set.call(el,\"" + BrowserStepCodec.escape(value) + "\");}else{el.value=\"" + BrowserStepCodec.escape(value) + "\";}el.dispatchEvent(new Event('input',{bubbles:true}));el.dispatchEvent(new Event('change',{bubbles:true}));return JSON.stringify({ok:true});})()";
                break;
            }
            case "scroll": {
                String to = step.optString("to", "");
                int dy = step.optInt("dy", 0);
                js = "(()=>{if('top'==='" + BrowserStepCodec.escape(to) + "'){window.scrollTo(0,0);}else if('bottom'==='" + BrowserStepCodec.escape(to) + "'){window.scrollTo(0,document.body.scrollHeight);}else{window.scrollBy(0," + dy + ");}return JSON.stringify({ok:true});})()";
                break;
            }
            case "navigate": {
                String url = step.optString("url", "");
                runOnMainSync(() -> tab.webView.loadUrl(url));
                return "{\"ok\":true}";
            }
            case "wait":
                return execWait(tab, step, stepTimeout);
            case "press":
                return execPress(tab, step);
            default:
                return "{\"ok\":false,\"error\":{\"code\":\"unknown_action\",\"message\":\"未知动作: "
                    + BrowserStepCodec.escape(type) + "\"}}";
        }
        EvalResult result = evaluateScript(tab, js, true);
        return result.value == null
            ? "{\"ok\":false,\"error\":{\"code\":\"empty\",\"message\":\"步骤未返回结果\"}}"
            : String.valueOf(result.value);
    }

    /**
     * `wait` 步骤：固定毫秒等待（Handler.postDelayed，不阻塞主线程），或轮询等待
     * 选择器元素出现；超时返回 `timeout` 错误码。
     */
    private String execWait(BrowserTab tab, JSONObject step, long stepTimeout) {
        long ms = step.optLong("ms", 0);
        String selector = step.optString("selector", "");
        if (selector == null || selector.isEmpty()) {
            long waitMs = ms <= 0 ? 0L : Math.min(ms, stepTimeout);
            if (waitMs > 0 && !waitOnMainHandler(waitMs, stepTimeout)) {
                return BrowserStepCodec.timeoutStep("等待超时");
            }
            return "{\"ok\":true}";
        }
        long deadline = SystemClock.uptimeMillis() + stepTimeout;
        final long interval = 200L;
        while (SystemClock.uptimeMillis() < deadline) {
            EvalResult r = evaluateScript(tab, BrowserStepCodec.waitSelectorJs(selector), false);
            if (r.value != null && r.value.contains("\"found\":true")) {
                return "{\"ok\":true}";
            }
            long left = deadline - SystemClock.uptimeMillis();
            if (left <= 0) break;
            if (!waitOnMainHandler(Math.min(interval, left), stepTimeout)) {
                break;
            }
        }
        return BrowserStepCodec.timeoutStep("等待选择器元素超时: " + BrowserStepCodec.escape(selector));
    }

    /** 在主线程 Handler 上延迟 `waitMs`，等待期间阻塞当前执行线程而不阻塞主线程。 */
    private boolean waitOnMainHandler(long waitMs, long stepTimeout) {
        final CountDownLatch latch = new CountDownLatch(1);
        mMainHandler.postDelayed(latch::countDown, waitMs);
        try {
            return latch.await(stepTimeout, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    /** `press` 步骤：优先派发真实按键事件；不被消费时回退到页面内 KeyboardEvent。 */
    private String execPress(BrowserTab tab, JSONObject step) {
        String key = step.optString("key", "");
        int keyCode = mapKeyCode(key);
        boolean dispatched = false;
        if (keyCode != KeyEvent.KEYCODE_UNKNOWN) {
            final boolean[] ok = {false};
            runOnMainSync(() -> {
                long now = SystemClock.uptimeMillis();
                KeyEvent down = new KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0);
                KeyEvent up = new KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0);
                boolean d = tab.webView.dispatchKeyEvent(down);
                boolean u = tab.webView.dispatchKeyEvent(up);
                ok[0] = d && u;
            });
            dispatched = ok[0];
        }
        if (!dispatched) {
            EvalResult r = evaluateScript(tab, BrowserStepCodec.pressKeyJs(key), false);
            if (r.value != null && r.value.contains("\"ok\":true")) {
                return "{\"ok\":true}";
            }
            return "{\"ok\":false,\"error\":{\"code\":\"press_failed\",\"message\":\"按键无法派发: "
                + BrowserStepCodec.escape(key) + "\"}}";
        }
        return "{\"ok\":true}";
    }

    /** 命名按键映射到 Android KeyEvent 键码；无法识别返回 {@link KeyEvent#KEYCODE_UNKNOWN}。 */
    private static int mapKeyCode(String key) {
        if (key == null) return KeyEvent.KEYCODE_UNKNOWN;
        switch (key.trim().toLowerCase(Locale.ROOT)) {
            case "enter":
            case "return":
                return KeyEvent.KEYCODE_ENTER;
            case "back":
                return KeyEvent.KEYCODE_BACK;
            case "escape":
            case "esc":
                return KeyEvent.KEYCODE_ESCAPE;
            case "tab":
                return KeyEvent.KEYCODE_TAB;
            case "space":
            case "spacebar":
            case " ":
                return KeyEvent.KEYCODE_SPACE;
            case "up":
            case "arrowup":
                return KeyEvent.KEYCODE_DPAD_UP;
            case "down":
            case "arrowdown":
                return KeyEvent.KEYCODE_DPAD_DOWN;
            case "left":
            case "arrowleft":
                return KeyEvent.KEYCODE_DPAD_LEFT;
            case "right":
            case "arrowright":
                return KeyEvent.KEYCODE_DPAD_RIGHT;
            case "home":
                return KeyEvent.KEYCODE_MOVE_HOME;
            case "end":
                return KeyEvent.KEYCODE_MOVE_END;
            case "delete":
            case "backspace":
                return KeyEvent.KEYCODE_DEL;
            case "menu":
                return KeyEvent.KEYCODE_MENU;
            case "search":
                return KeyEvent.KEYCODE_SEARCH;
            default:
                return KeyEvent.KEYCODE_UNKNOWN;
        }
    }

    private static JSONObject parseStepResult(String stepJson) {
        if (stepJson == null || !stepJson.startsWith("{")) return null;
        try {
            return new JSONObject(stepJson);
        } catch (Exception e) {
            return null;
        }
    }

    private String cmdScreenshot(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        markAgentActive(tab, true);
        Bitmap bitmap = null;
        String path = null;
        int width = 0;
        int height = 0;
        try {
            width = tab.webView.getWidth();
            height = tab.webView.getHeight();
            if (width <= 0 || height <= 0) {
                markAgentActive(tab, false);
                return errorJson("webview_error", "WebView 当前不可见，无法截图", "请先在前台打开该标签");
            }
            bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(bitmap);
            tab.webView.draw(canvas);
            File dir = ensureDir(DIR_SHOTS);
            File outFile = new File(dir, UUID.randomUUID().toString() + ".png");
            FileOutputStream fos = new FileOutputStream(outFile);
            bitmap.compress(Bitmap.CompressFormat.PNG, 80, fos);
            fos.flush();
            fos.close();
            path = outFile.getAbsolutePath();
            tab.screenshotPath = path;
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "screenshot failed", t);
            markAgentActive(tab, false);
            return errorJson("webview_error", "截图失败", t.getMessage());
        } finally {
            if (bitmap != null) bitmap.recycle();
        }
        markAgentActive(tab, false);
        JSONObject data = new JSONObject();
        try {
            data.put("path", path);
            data.put("width", width);
            data.put("height", height);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdConsoleLogs(JSONObject args) {
        BrowserTab tab = resolveTab(args);
        if (tab == null) return noSuchTab();
        int limit = args.optInt("limit", BrowserTab.MAX_CONSOLE_LOGS);
        List<BrowserTab.ConsoleEntry> logs = tab.getConsoleLogs();
        JSONArray array = new JSONArray();
        int from = Math.max(0, logs.size() - limit);
        for (int i = from; i < logs.size(); i++) {
            BrowserTab.ConsoleEntry entry = logs.get(i);
            JSONObject item = new JSONObject();
            try {
                item.put("level", entry.level);
                item.put("message", entry.message);
                item.put("time", entry.timeMs);
            } catch (Exception ignored) {
            }
            array.put(item);
        }
        JSONObject data = new JSONObject();
        try {
            data.put("logs", array);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdSetSettings(JSONObject args) {
        if (args.has("webContentsDebugging")) {
            mWebContentsDebugging = args.optBoolean("webContentsDebugging", true);
            applyWebContentsDebugging();
        }
        if (args.has("idleTimeoutMinutes")) {
            mIdleTimeoutMinutes = args.optInt("idleTimeoutMinutes", 10);
        }
        if (args.has("customUserAgent")) {
            mCustomUserAgent = args.optString("customUserAgent", "");
            for (BrowserTab tab : mTabs.values()) {
                if (!mCustomUserAgent.isEmpty()) {
                    tab.webView.getSettings().setUserAgentString(mCustomUserAgent);
                }
            }
        }
        resetIdleTimer();
        JSONObject data = new JSONObject();
        try {
            data.put("ok", true);
        } catch (Exception ignored) {
        }
        return okData(data);
    }

    private String cmdProcessStats() {
        JSONObject data = new JSONObject();
        try {
            data.put("pid", Process.myPid());
            data.put("pssKb", readPssKb());
        } catch (Throwable ignored) {
        }
        return okData(data);
    }

    /** 读取 PSS（KB）；低版本无对应 API 时返回 -1，不抛错误。 */
    private static long readPssKb() {
        try {
            return Debug.getPss() / 1024;
        } catch (Throwable t) {
            return -1;
        }
    }

    // ======================================================================
    // 内部实现
    // ======================================================================

    private WebView createConfiguredWebView() {
        WebView webView = new WebView(getApplicationContext());
        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setDatabaseEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setSupportZoom(false);
        settings.setBuiltInZoomControls(false);
        if (!mCustomUserAgent.isEmpty()) {
            settings.setUserAgentString(mCustomUserAgent);
        }
        webView.setWebViewClient(new BridgeWebViewClient());
        webView.setWebChromeClient(new BridgeWebChromeClient());
        return webView;
    }

    private void attachWebView(BrowserTab tab) {
        mOffscreenContainer.addView(tab.webView, new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
    }

    private BrowserTab resolveTab(JSONObject args) {
        String tabId = args.optString("tabId", "");
        if (tabId == null || tabId.isEmpty()) {
            tabId = mActiveTabId;
        }
        if (tabId == null) return null;
        return mTabs.get(tabId);
    }

    /** 在主线程同步执行 WebView / 视图操作；已在主线程则直接运行。 */
    private void runOnMainSync(Runnable action) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            action.run();
            return;
        }
        final CountDownLatch latch = new CountDownLatch(1);
        mMainHandler.post(() -> {
            try {
                action.run();
            } finally {
                latch.countDown();
            }
        });
        try {
            if (!latch.await(DEFAULT_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
                throw new RuntimeException("main-thread operation timed out");
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new RuntimeException("main-thread operation interrupted", e);
        }
    }

    private EvalResult evaluateScript(BrowserTab tab, String script, boolean awaitPromise) {
        final AtomicReference<String> valueRef = new AtomicReference<>();
        final CountDownLatch latch = new CountDownLatch(1);
        String wrapped = "(function(){ try { var p = Promise.resolve((async()=>{" + script + "})());"
            + (awaitPromise ? "return Promise.resolve(p);" : "return p;")
            + "} catch(e){ return Promise.reject(e); } })()";
        runOnMainSync(() -> tab.webView.evaluateJavascript(wrapped, value -> {
            valueRef.set(value);
            latch.countDown();
        }));
        try {
            latch.await(LONG_TIMEOUT_MS, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            EvalResult err = new EvalResult();
            err.value = "{\"ok\":false,\"error\":\"interrupted\"}";
            return err;
        }
        EvalResult result = new EvalResult();
        result.value = decodeEvalResult(valueRef.get());
        return maybeTruncateEval(result);
    }

    private static String decodeEvalResult(String value) {
        if (value == null) return null;
        String v = value.trim();
        if (v.startsWith("\"") && v.endsWith("\"") && v.length() >= 2) {
            return unescapeJsonString(v.substring(1, v.length() - 1));
        }
        return v;
    }

    private static String unescapeJsonString(String s) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '\\' && i + 1 < s.length()) {
                char n = s.charAt(++i);
                switch (n) {
                    case 'n': sb.append('\n'); break;
                    case 't': sb.append('\t'); break;
                    case 'r': sb.append('\r'); break;
                    case '\\': sb.append('\\'); break;
                    case '"': sb.append('"'); break;
                    case '/': sb.append('/'); break;
                    case 'u':
                        if (i + 4 < s.length()) {
                            sb.append((char) Integer.parseInt(s.substring(i + 1, i + 5), 16));
                            i += 4;
                        }
                        break;
                    default: sb.append(n);
                }
            } else {
                sb.append(c);
            }
        }
        return sb.toString();
    }

    private EvalResult maybeTruncateEval(EvalResult result) {
        if (result.value != null && result.value.length() > MAX_PACKET_BYTES) {
            File out = writeLargeOutput(result.value);
            result.truncated = true;
            result.preview = result.value.substring(0, Math.min(PREVIEW_CHARS, result.value.length()));
            result.fullOutputPath = out.getAbsolutePath();
            result.value = result.preview;
        }
        return result;
    }

    private JSONObject maybeTruncate(JSONObject data, String textKey) {
        try {
            String text = data.optString(textKey, "");
            if (text.length() > MAX_PACKET_BYTES) {
                File out = writeLargeOutput(text);
                data.put("truncated", true);
                data.put("preview", text.substring(0, Math.min(PREVIEW_CHARS, text.length())));
                data.put("fullOutputPath", out.getAbsolutePath());
                data.put(textKey, data.getString("preview"));
            }
        } catch (Exception ignored) {
        }
        return data;
    }

    private File writeLargeOutput(String content) {
        File dir = ensureDir(DIR_OUT);
        File outFile = new File(dir, UUID.randomUUID().toString() + ".txt");
        try {
            FileOutputStream fos = new FileOutputStream(outFile);
            fos.write(content.getBytes("UTF-8"));
            fos.flush();
            fos.close();
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "write large output failed", t);
        }
        return outFile;
    }

    private File ensureDir(String path) {
        File dir = new File(path);
        if (!dir.exists()) dir.mkdirs();
        return dir;
    }

    private void markAgentActive(BrowserTab tab, boolean active) {
        tab.agentActive = active;
        emitEvent("tabs_changed", tab);
    }

    private void emitEvent(String type, BrowserTab tab) {
        JSONObject event = new JSONObject();
        try {
            event.put("type", type);
            if (tab != null) {
                event.put("tabId", tab.tabId);
                event.put("url", tab.url);
                event.put("title", tab.title);
            }
        } catch (Exception ignored) {
        }
        emitRaw(event.toString());
    }

    private void emitRaw(String eventJson) {
        IBrowserBridgeCallback cb = mCallback;
        if (cb == null) return;
        try {
            cb.onBrowserEvent(eventJson);
        } catch (Throwable t) {
            // Binder 可能失效，清理回调引用
            mCallback = null;
            Logger.logDebug(LOG_TAG, "browser callback dead: " + t.getMessage());
        }
    }

    // ----------------------------------------------------------------------
    // 生命周期 / 闲置回收
    // ----------------------------------------------------------------------

    /** 由 BrowserActivity 通知前台附着状态。 */
    public void setForegroundAttached(boolean attached) {
        mForegroundAttached = attached;
        resetIdleTimer();
    }

    private void resetIdleTimer() {
        mMainHandler.removeCallbacks(mIdleRunnable);
        if (mIdleTimeoutMinutes < 0) return; // 负数：永不自动回收
        if (mForegroundAttached) return;
        long delay = mIdleTimeoutMinutes <= 0 ? 0L : mIdleTimeoutMinutes * 60_000L;
        mMainHandler.postDelayed(mIdleRunnable, delay);
    }

    private boolean isIdleEligible() {
        if (mForegroundAttached) return false;
        for (BrowserTab tab : mTabs.values()) {
            if (tab.agentActive || tab.loading) return false;
        }
        return true;
    }

    private void handleIdleTimeout() {
        if (!isIdleEligible()) {
            resetIdleTimer();
            return;
        }
        Logger.logDebug(LOG_TAG, "browser idle timeout, releasing process");
        saveSnapshot();
        destroyAllTabs();
        emitRaw("{\"type\":\"idle_killed\"}");
        stopSelf();
        Process.killProcess(Process.myPid());
    }

    private void cmdShutdown() {
        mMainHandler.post(() -> {
            saveSnapshot();
            destroyAllTabs();
            stopSelf();
            Process.killProcess(Process.myPid());
        });
    }

    private void destroyTab(BrowserTab tab) {
        if (tab == null) return;
        try {
            try {
                tab.webView.loadUrl("about:blank");
            } catch (Throwable ignored) {
            }
            mOffscreenContainer.removeView(tab.webView);
            tab.webView.stopLoading();
            tab.webView.destroy();
        } catch (Throwable t) {
            Logger.logDebug(LOG_TAG, "destroy tab failed: " + t.getMessage());
        }
    }

    private void destroyAllTabs() {
        for (BrowserTab tab : mTabs.values()) {
            destroyTab(tab);
        }
        mTabs.clear();
        mActiveTabId = null;
    }

    private void saveSnapshot() {
        try {
            File dir = new File(getFilesDir(), "browser");
            if (!dir.exists()) dir.mkdirs();
            JSONArray array = new JSONArray();
            for (BrowserTab tab : mTabs.values()) {
                JSONObject item = new JSONObject();
                item.put("tabId", tab.tabId);
                item.put("url", tab.url);
                item.put("title", tab.title);
                item.put("createdAt", tab.createdAt);
                array.put(item);
            }
            File snapshot = new File(dir, "tabs_snapshot.json");
            FileOutputStream fos = new FileOutputStream(snapshot);
            fos.write(array.toString().getBytes("UTF-8"));
            fos.flush();
            fos.close();
        } catch (Throwable t) {
            Logger.logStackTraceWithMessage(LOG_TAG, "save browser snapshot failed", t);
        }
    }

    private void applyWebContentsDebugging() {
        WebView.setWebContentsDebuggingEnabled(mWebContentsDebugging);
    }

    @Override
    public void onDestroy() {
        mMainHandler.removeCallbacks(mIdleRunnable);
        destroyAllTabs();
        sInstance = null;
        super.onDestroy();
    }

    // ======================================================================
    // WebView 客户端
    // ======================================================================

    private final class BridgeWebViewClient extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, String url) {
            return false;
        }

        @Override
        public void onPageStarted(WebView view, String url, android.graphics.Bitmap favicon) {
            BrowserTab tab = findTabForView(view);
            if (tab != null) {
                tab.loading = true;
                tab.url = url;
                emitEvent("loading_started", tab);
            }
        }

        @Override
        public void onPageFinished(WebView view, String url) {
            BrowserTab tab = findTabForView(view);
            if (tab != null) {
                tab.loading = false;
                tab.url = url;
                emitEvent("loading_finished", tab);
                resetIdleTimer();
            }
        }

        @Override
        public void onReceivedError(WebView view, int errorCode, String description, String url) {
            BrowserTab tab = findTabForView(view);
            if (tab != null) {
                JSONObject event = new JSONObject();
                try {
                    event.put("type", "page_error");
                    event.put("tabId", tab.tabId);
                    event.put("url", url);
                    event.put("description", description);
                } catch (Exception ignored) {
                }
                emitRaw(event.toString());
            }
        }
    }

    private final class BridgeWebChromeClient extends WebChromeClient {
        @Override
        public void onConsoleMessage(String message, int lineNumber, String sourceId) {
            BrowserTab tab = activeTab();
            if (tab != null) {
                tab.addConsoleLog("log", message + " @" + sourceId + ":" + lineNumber, System.currentTimeMillis());
            }
        }

        @Override
        public boolean onConsoleMessage(android.webkit.ConsoleMessage consoleMessage) {
            BrowserTab tab = activeTab();
            if (tab != null) {
                tab.addConsoleLog(String.valueOf(consoleMessage.messageLevel()),
                    consoleMessage.message(), System.currentTimeMillis());
                JSONObject event = new JSONObject();
                try {
                    event.put("type", "console");
                    event.put("tabId", tab.tabId);
                    event.put("level", String.valueOf(consoleMessage.messageLevel()));
                    event.put("message", consoleMessage.message());
                } catch (Exception ignored) {
                }
                emitRaw(event.toString());
            }
            return true;
        }

        @Override
        public void onProgressChanged(WebView view, int newProgress) {
            BrowserTab tab = findTabForView(view);
            if (tab != null) {
                JSONObject event = new JSONObject();
                try {
                    event.put("type", "loading_progress");
                    event.put("tabId", tab.tabId);
                    event.put("progress", newProgress);
                } catch (Exception ignored) {
                }
                emitRaw(event.toString());
            }
        }

        @Override
        public void onReceivedTitle(WebView view, String title) {
            BrowserTab tab = findTabForView(view);
            if (tab != null) {
                tab.title = title;
                emitEvent("tab_updated", tab);
            }
        }
    }

    private BrowserTab activeTab() {
        String id = mActiveTabId;
        return id == null ? null : mTabs.get(id);
    }

    private BrowserTab findTabForView(WebView view) {
        if (view == null) return null;
        for (BrowserTab tab : mTabs.values()) {
            if (tab.webView == view) return tab;
        }
        return null;
    }

    // ======================================================================
    // 信封与工具
    // ======================================================================

    private static String okData(JSONObject data) {
        JSONObject envelope = new JSONObject();
        try {
            envelope.put("ok", true);
            envelope.put("data", data == null ? new JSONObject() : data);
        } catch (Exception ignored) {
        }
        return envelope.toString();
    }

    private static String errorJson(String code, String message, String hint) {
        JSONObject envelope = new JSONObject();
        JSONObject error = new JSONObject();
        try {
            error.put("code", code);
            error.put("message", message);
            if (hint != null) error.put("hint", hint);
            envelope.put("ok", false);
            envelope.put("error", error);
        } catch (Exception ignored) {
        }
        return envelope.toString();
    }

    private static String noSuchTab() {
        return errorJson("no_such_tab", "标签不存在", "可先调用 open 创建标签");
    }

    /** eval 结果载体。 */
    private static final class EvalResult {
        String value;
        boolean truncated;
        String preview;
        String fullOutputPath;
    }

    /** Binder 桩：普通方法投递主线程执行；`act` 序列在调用线程执行，内部跳转主线程。 */
    private final class BridgeStub extends IBrowserBridge.Stub {
        @Override
        public String call(final String method, final String argsJson) {
            if ("act".equals(method)) {
                // 批量动作序列在专用执行线程上顺序跑，步骤里的 WebView 操作经
                // {@link #runOnMainSync} 跳转主线程，避免阻塞主线程。
                try {
                    return dispatch(method, argsJson);
                } catch (Throwable t) {
                    Logger.logStackTraceWithMessage(LOG_TAG, "browser method failed: " + method, t);
                    return errorJson("internal", "内部错误", t.getMessage());
                }
            }
            final AtomicReference<String> result = new AtomicReference<>();
            final CountDownLatch latch = new CountDownLatch(1);
            long timeout = isLongMethod(method) ? LONG_TIMEOUT_MS : DEFAULT_TIMEOUT_MS;
            mMainHandler.post(() -> {
                try {
                    result.set(dispatch(method, argsJson));
                } catch (Throwable t) {
                    result.set(errorJson("internal", "内部错误", t.getMessage()));
                } finally {
                    latch.countDown();
                }
            });
            try {
                if (!latch.await(timeout, TimeUnit.MILLISECONDS)) {
                    return errorJson("timeout", "浏览器操作超时", method);
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return errorJson("internal", "等待中断", null);
            }
            return result.get();
        }

        @Override
        public void setCallback(IBrowserBridgeCallback cb) {
            mCallback = cb;
        }
    }

    private static boolean isLongMethod(String method) {
        return "eval".equals(method) || "snapshot".equals(method) || "screenshot".equals(method)
            || "act".equals(method);
    }
}
