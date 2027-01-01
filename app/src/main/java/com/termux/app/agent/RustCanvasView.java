package com.termux.app.agent;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Rect;
import android.os.SystemClock;
import android.util.AttributeSet;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

import com.termux.R;

import org.json.JSONObject;

import java.nio.ByteBuffer;

/**
 * 承载 Rust 自绘 UI 的自定义 {@link View}（冻结契约 C）。
 * <p>
 * 职责：
 * <ul>
 *     <li>持有与视图等大的 ARGB_8888 像素缓冲，绘制时交给 {@code nativeRenderPage} 光栅化；</li>
 *     <li>转发触摸、硬件按键事件到 Rust；</li>
 *     <li>通过 {@link InputConnection} 实现软键盘 / 中文输入法桥（§10.6）。</li>
 * </ul>
 * 视图不含业务逻辑，布局、文本、组件全部由 Rust 侧绘制。
 */
public class RustCanvasView extends View {

    private static final int MAX_POINTERS = 5;

    /** 触摸动作映射（与 nativeTouchEvent 约定一致）。 */
    private static final int ACTION_DOWN = 0;
    private static final int ACTION_MOVE = 1;
    private static final int ACTION_UP = 2;
    private static final int ACTION_CANCEL = 3;

    private int mPageId;
    private Bitmap mBitmap;
    private ByteBuffer mPixelBuffer;
    private int mBackgroundColor;
    private boolean mDisallowParentIntercept;

    public RustCanvasView(Context context) {
        this(context, AgentPageIds.PAGE_AGENT);
    }

    public RustCanvasView(Context context, int pageId) {
        super(context);
        init(context, pageId);
    }

    public RustCanvasView(Context context, AttributeSet attrs) {
        super(context, attrs);
        init(context, AgentPageIds.PAGE_AGENT);
    }

    private void init(Context context, int pageId) {
        mPageId = pageId;
        mBackgroundColor = context.getResources().getColor(R.color.agent_bg);
        setFocusable(true);
        setFocusableInTouchMode(true);
        setClickable(true);
    }

    /** 设置页 ID（须在附着窗口前调用）。 */
    public void setPageId(int pageId) {
        mPageId = pageId;
    }

    /** 返回当前页 ID。 */
    public int getPageId() {
        return mPageId;
    }

    /**
     * 设置是否禁止父容器拦截触摸事件。默认 {@code false}：横滑切屏由宿主容器判定，
     * 不在按下时盲目阻止外层手势。
     */
    public void setDisallowParentIntercept(boolean disallow) {
        mDisallowParentIntercept = disallow;
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        AgentNativeBridge.registerPageView(mPageId, this);
    }

    @Override
    protected void onDetachedFromWindow() {
        AgentNativeBridge.unregisterPageView(mPageId);
        super.onDetachedFromWindow();
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {
        super.onSizeChanged(w, h, oldw, oldh);
        if (w > 0 && h > 0) {
            mBitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
            mBitmap.setPremultiplied(true);
            mPixelBuffer = ByteBuffer.allocateDirect(w * h * 4);
        } else {
            mBitmap = null;
            mPixelBuffer = null;
        }
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (mBitmap == null || getWidth() == 0 || getHeight() == 0) {
            canvas.drawColor(mBackgroundColor);
            return;
        }
        float density = getResources().getDisplayMetrics().density;
        boolean painted = AgentNativeBridge.nativeRenderPage(mPageId, mBitmap, density,
            SystemClock.uptimeMillis());
        if (painted) {
            canvas.drawBitmap(mBitmap, 0, 0, null);
        } else {
            canvas.drawColor(mBackgroundColor);
        }
    }

    // ======================================================================
    // 触摸转发
    // ======================================================================

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (mDisallowParentIntercept && getParent() != null) {
            getParent().requestDisallowInterceptTouchEvent(true);
        }

        int action = mapAction(event.getActionMasked());
        int pointerCount = Math.min(event.getPointerCount(), MAX_POINTERS);
        long timeMs = event.getEventTime();

        for (int i = 0; i < pointerCount; i++) {
            int pointerId = event.getPointerId(i);
            float x = event.getX(i);
            float y = event.getY(i);
            AgentNativeBridge.nativeTouchEvent(mPageId, action, pointerId, x, y, timeMs);
        }
        return true;
    }

    private static int mapAction(int maskedAction) {
        switch (maskedAction) {
            case MotionEvent.ACTION_DOWN:
                return ACTION_DOWN;
            case MotionEvent.ACTION_MOVE:
                return ACTION_MOVE;
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP:
                return ACTION_UP;
            case MotionEvent.ACTION_CANCEL:
                return ACTION_CANCEL;
            default:
                return ACTION_MOVE;
        }
    }

    // ======================================================================
    // 硬件按键转发
    // ======================================================================

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (AgentNativeBridge.nativeHandleKey(mPageId, keyCode, KeyEvent.ACTION_DOWN)) {
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    @Override
    public boolean onKeyUp(int keyCode, KeyEvent event) {
        if (AgentNativeBridge.nativeHandleKey(mPageId, keyCode, KeyEvent.ACTION_UP)) {
            return true;
        }
        return super.onKeyUp(keyCode, event);
    }

    // ======================================================================
    // 软键盘 / 输入法桥
    // ======================================================================

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
        outAttrs.inputType = EditorInfo.TYPE_CLASS_TEXT
            | EditorInfo.TYPE_TEXT_FLAG_MULTI_LINE
            | EditorInfo.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
        outAttrs.imeOptions = EditorInfo.IME_ACTION_NONE | EditorInfo.IME_FLAG_NO_ENTER_ACTION;
        return new AgentInputConnection(this);
    }

    @Override
    protected void onFocusChanged(boolean gainFocus, int direction, Rect previouslyFocusedRect) {
        super.onFocusChanged(gainFocus, direction, previouslyFocusedRect);
        requestLayout();
        invalidate();
        JSONObject args = new JSONObject();
        try {
            args.put("focused", gainFocus);
        } catch (Exception ignored) {
        }
        AgentNativeBridge.nativeImeCommand(mPageId, "focus", args.toString());
    }

    /**
     * 把 {@link InputConnection} 操作映射为 {@code nativeImeCommand} 的桥接实现。
     */
    private final class AgentInputConnection extends android.view.inputmethod.BaseInputConnection {

        AgentInputConnection(View view) {
            super(view, true);
        }

        @Override
        public boolean setComposingText(CharSequence text, int newCursorPosition) {
            JSONObject args = buildArgs(text == null ? "" : text.toString(), newCursorPosition);
            AgentNativeBridge.nativeImeCommand(mPageId, "setComposing", args.toString());
            return super.setComposingText(text, newCursorPosition);
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPosition) {
            JSONObject args = buildArgs(text == null ? "" : text.toString(), newCursorPosition);
            AgentNativeBridge.nativeImeCommand(mPageId, "commit", args.toString());
            return super.commitText(text, newCursorPosition);
        }

        @Override
        public boolean finishComposingText() {
            AgentNativeBridge.nativeImeCommand(mPageId, "finishComposing", "{}");
            return super.finishComposingText();
        }

        @Override
        public boolean deleteSurroundingText(int beforeLength, int afterLength) {
            JSONObject args = new JSONObject();
            try {
                args.put("beforeLength", beforeLength);
                args.put("afterLength", afterLength);
            } catch (Exception ignored) {
            }
            AgentNativeBridge.nativeImeCommand(mPageId, "deleteSurroundingText", args.toString());
            return super.deleteSurroundingText(beforeLength, afterLength);
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
            JSONObject args = new JSONObject();
            try {
                args.put("beforeLength", beforeLength);
                args.put("afterLength", afterLength);
                args.put("byCodePoints", true);
            } catch (Exception ignored) {
            }
            AgentNativeBridge.nativeImeCommand(mPageId, "deleteSurroundingText", args.toString());
            return super.deleteSurroundingTextInCodePoints(beforeLength, afterLength);
        }

        @Override
        public CharSequence getTextBeforeCursor(int length, int flags) {
            JSONObject args = new JSONObject();
            try {
                args.put("length", length);
                args.put("required", flags);
            } catch (Exception ignored) {
            }
            return readTextArg(AgentNativeBridge.nativeImeCommand(mPageId,
                "getTextBeforeCursor", args.toString()));
        }

        @Override
        public CharSequence getTextAfterCursor(int length, int flags) {
            JSONObject args = new JSONObject();
            try {
                args.put("length", length);
                args.put("required", flags);
            } catch (Exception ignored) {
            }
            return readTextArg(AgentNativeBridge.nativeImeCommand(mPageId,
                "getTextAfterCursor", args.toString()));
        }

        @Override
        public CharSequence getSelectedText(int flags) {
            JSONObject args = new JSONObject();
            try {
                args.put("required", flags);
            } catch (Exception ignored) {
            }
            return readTextArg(AgentNativeBridge.nativeImeCommand(mPageId,
                "getSelectedText", args.toString()));
        }

        @Override
        public boolean setSelection(int start, int end) {
            JSONObject args = new JSONObject();
            try {
                args.put("start", start);
                args.put("end", end);
            } catch (Exception ignored) {
            }
            AgentNativeBridge.nativeImeCommand(mPageId, "setSelection", args.toString());
            return super.setSelection(start, end);
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            JSONObject args = new JSONObject();
            try {
                args.put("keyCode", event.getKeyCode());
                args.put("action", event.getAction());
            } catch (Exception ignored) {
            }
            AgentNativeBridge.nativeImeCommand(mPageId, "keyEvent", args.toString());
            return super.sendKeyEvent(event);
        }

        @Override
        public boolean performEditorAction(int actionCode) {
            JSONObject args = new JSONObject();
            try {
                args.put("action", actionCode);
            } catch (Exception ignored) {
            }
            AgentNativeBridge.nativeImeCommand(mPageId, "editorAction", args.toString());
            return super.performEditorAction(actionCode);
        }

        private JSONObject buildArgs(String text, int newCursorPosition) {
            JSONObject args = new JSONObject();
            try {
                args.put("text", text);
                args.put("newCursorPosition", newCursorPosition);
            } catch (Exception ignored) {
            }
            return args;
        }

        private CharSequence readTextArg(String resultJson) {
            if (resultJson == null || resultJson.length() == 0) return "";
            try {
                JSONObject json = new JSONObject(resultJson);
                return json.optString("text", "");
            } catch (Exception e) {
                return "";
            }
        }
    }

    /** 取得当前像素缓冲（供调试 / 后续扩展）。 */
    public ByteBuffer getPixelBuffer() {
        return mPixelBuffer;
    }

    /** 便于在需要时隐藏软键盘（预留入口）。 */
    public void hideSoftKeyboard() {
        InputMethodManager imm = (InputMethodManager) getContext()
            .getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) {
            imm.hideSoftInputFromWindow(getWindowToken(), 0);
        }
    }

    /** 兜底背景色只读访问（供宿主布局判定）。 */
    public int getBackgroundColor() {
        return mBackgroundColor;
    }
}
