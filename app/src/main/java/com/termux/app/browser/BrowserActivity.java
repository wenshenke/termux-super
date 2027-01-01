package com.termux.app.browser;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.appcompat.app.AppCompatActivity;

import com.termux.app.agent.AgentNativeBridge;
import com.termux.app.agent.AgentPageIds;
import com.termux.app.agent.AgentRuntimeHolder;
import com.termux.app.agent.RustCanvasView;

import org.json.JSONObject;

/**
 * {@code :browser} 进程内的全屏浏览界面（冻结契约 F）。
 * <p>
 * 三段式布局：顶部 Rust 自绘地址栏（pageId=40）、中部 WebView 容器、底部 Rust 自绘工具栏
 * （pageId=41）。WebView 实例由 {@link BrowserService} 持有，创建 / 销毁不经过本界面重建。
 * <p>
 * 本进程内 Rust 渲染层产生的 UI 动作通过 {@link AgentNativeBridge#nativePollBrowserUiAction()}
 * 轮询取得，再转交给 BrowserService 执行。
 */
public final class BrowserActivity extends AppCompatActivity {

    /** Intent extra：目标标签 ID。 */
    public static final String EXTRA_TAB_ID = "tab_id";
    /** Intent extra：要打开的 URL。 */
    public static final String EXTRA_URL = "url";

    private static final long INIT_TIMEOUT_MS = 3000L;
    private static final long POLL_INTERVAL_MS = 200L;

    private final Handler mMainHandler = new Handler(Looper.getMainLooper());
    private final ServiceConnection mServiceConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            mBridge = IBrowserBridge.Stub.asInterface(service);
            attachCurrentTab();
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            mBridge = null;
        }
    };

    private IBrowserBridge mBridge;
    private FrameLayout mWebContainer;
    private BrowserTab mCurrentTab;
    private boolean mResumed;
    private boolean mBound;

    private final Runnable mPollRunnable = new Runnable() {
        @Override
        public void run() {
            if (!mResumed) return;
            pollBrowserUiAction();
            mMainHandler.postDelayed(this, POLL_INTERVAL_MS);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        AgentRuntimeHolder.initBrowserUiProcess(this);
        boolean ready = AgentRuntimeHolder.awaitInitialized(INIT_TIMEOUT_MS);
        if (!ready || !AgentRuntimeHolder.isInitialized()) {
            showInitError(AgentRuntimeHolder.getInitErrorMessage());
            finish();
            return;
        }

        buildLayout();

        Intent serviceIntent = new Intent(this, BrowserService.class);
        mBound = bindService(serviceIntent, mServiceConnection, Context.BIND_AUTO_CREATE);
        if (!mBound) {
            showInitError("浏览器服务启动失败");
            finish();
        }
    }

    private void buildLayout() {
        float density = getResources().getDisplayMetrics().density;
        int topHeight = Math.round(46 * density);
        int bottomHeight = Math.round(44 * density);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        RustCanvasView topBar = new RustCanvasView(this, AgentPageIds.PAGE_BROWSER_TOP);
        root.addView(topBar, new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, topHeight));

        mWebContainer = new FrameLayout(this);
        root.addView(mWebContainer, new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        RustCanvasView bottomBar = new RustCanvasView(this, AgentPageIds.PAGE_BROWSER_BOTTOM);
        root.addView(bottomBar, new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, bottomHeight));

        setContentView(root);
    }

    private void attachCurrentTab() {
        BrowserService service = BrowserService.getInstance();
        if (service == null) return;
        String tabId = getIntent().getStringExtra(EXTRA_TAB_ID);
        String url = getIntent().getStringExtra(EXTRA_URL);
        mCurrentTab = service.attachTab(tabId, url, mWebContainer);
        pushBrowserState();
    }

    /** 把当前 WebView 的页面状态回传给 Rust 渲染层，刷新全屏地址栏 / 工具栏。 */
    private void pushBrowserState() {
        BrowserTab tab = mCurrentTab;
        if (tab == null || tab.webView == null) return;
        try {
            String webUrl = tab.webView.getUrl();
            JSONObject state = new JSONObject();
            state.put("url", webUrl != null ? webUrl : "");
            state.put("title", tab.webView.getTitle() != null ? tab.webView.getTitle() : "");
            state.put("secure", webUrl != null && webUrl.startsWith("https:"));
            state.put("canBack", tab.webView.canGoBack());
            state.put("canForward", tab.webView.canGoForward());
            AgentNativeBridge.nativeBrowserState(state.toString());
        } catch (Throwable t) {
            // 状态回传失败不影响浏览流程
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        mResumed = true;
        BrowserService service = BrowserService.getInstance();
        if (service != null) service.setForegroundAttached(true);
        mMainHandler.post(mPollRunnable);
    }

    @Override
    protected void onPause() {
        super.onPause();
        mResumed = false;
        mMainHandler.removeCallbacks(mPollRunnable);
        BrowserService service = BrowserService.getInstance();
        if (service != null) service.setForegroundAttached(false);
    }

    @Override
    public void onBackPressed() {
        if (mCurrentTab != null && mCurrentTab.webView.canGoBack()) {
            mCurrentTab.webView.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        BrowserService service = BrowserService.getInstance();
        if (service != null) {
            service.detachTab(mCurrentTab, mWebContainer);
        }
        mCurrentTab = null;
        if (mBound) {
            unbindService(mServiceConnection);
            mBound = false;
        }
        super.onDestroy();
    }

    // ======================================================================
    // Rust 渲染层 UI 动作轮询
    // ======================================================================

    private void pollBrowserUiAction() {
        pushBrowserState();
        String actionJson;
        try {
            actionJson = AgentNativeBridge.nativePollBrowserUiAction();
        } catch (Throwable t) {
            return;
        }
        if (actionJson == null || actionJson.isEmpty()) return;
        dispatchUiAction(actionJson);
    }

    private void dispatchUiAction(String actionJson) {
        JSONObject action;
        try {
            action = new JSONObject(actionJson);
        } catch (Exception e) {
            return;
        }
        String type = action.optString("action", "");
        try {
            switch (type) {
                case "back":
                    callBridge("tab_action", "{\"action\":\"back\"}");
                    break;
                case "forward":
                    callBridge("tab_action", "{\"action\":\"forward\"}");
                    break;
                case "reload":
                    callBridge("tab_action", "{\"action\":\"reload\"}");
                    break;
                case "stop":
                    callBridge("tab_action", "{\"action\":\"stop\"}");
                    break;
                case "open_url": {
                    String url = action.optString("url", "about:blank");
                    callBridge("open", "{\"url\":\"" + escapeJson(url) + "\",\"newTab\":false}");
                    break;
                }
                case "switch_tab": {
                    String tabId = action.optString("tabId", "");
                    if (!tabId.isEmpty()) {
                        callBridge("tabs_switch", "{\"tabId\":\"" + escapeJson(tabId) + "\"}");
                        BrowserService service = BrowserService.getInstance();
                        if (service != null) {
                            mCurrentTab = service.attachTab(tabId, null, mWebContainer);
                        }
                    }
                    break;
                }
                case "close_tab": {
                    String tabId = action.optString("tabId", "");
                    callBridge("tabs_close", "{\"tabId\":\"" + escapeJson(tabId) + "\"}");
                    finish();
                    break;
                }
                case "toggle_tabs":
                    // 标签概览浮层由 Rust 渲染层负责，Java 侧无需动作
                    break;
                case "copy_url":
                    copyCurrentUrl();
                    break;
                default:
                    break;
            }
        } catch (Throwable ignored) {
        }
    }

    private void callBridge(String method, String argsJson) {
        if (mBridge != null) {
            try {
                mBridge.call(method, argsJson);
            } catch (android.os.RemoteException ignored) {
            }
        }
    }

    private void copyCurrentUrl() {
        if (mCurrentTab == null) return;
        android.content.ClipboardManager clipboard =
            (android.content.ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard != null) {
            clipboard.setPrimaryClip(android.content.ClipData.newPlainText("url", mCurrentTab.url));
        }
    }

    private void showInitError(String message) {
        TextView textView = new TextView(this);
        textView.setText(message != null ? message : "浏览器初始化失败");
        textView.setPadding(48, 96, 48, 48);
        setContentView(textView);
    }

    private static String escapeJson(String input) {
        if (input == null) return "";
        return input.replace("\\", "\\\\").replace("\"", "\\\"");
    }
}
