package com.termux.shell.shell;

import android.content.Context;
import android.view.View;
import android.view.inputmethod.InputMethodManager;
import android.widget.FrameLayout;

/**
 * 第 2 屏（Termux）槽位容器：承载原版 activity_termux 视图树。
 * 非当前屏时阻断后代焦点并隐藏输入法，避免冷启动落第 1 屏时原版终端抢焦点/弹输入法。
 */
public class TermuxSlotContainer extends FrameLayout {

    public TermuxSlotContainer(Context context) {
        super(context);
    }

    /**
     * 标记本槽位是否为当前屏。
     * 当前屏：后代可获得焦点；非当前屏：阻断后代焦点、清除焦点并隐藏 IME。
     */
    public void setActive(boolean active) {
        setDescendantFocusability(active ? FOCUS_AFTER_DESCENDANTS : FOCUS_BLOCK_DESCENDANTS);
        if (!active) {
            clearFocus();
            InputMethodManager imm = (InputMethodManager)
                    getContext().getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null && getWindowToken() != null) {
                imm.hideSoftInputFromWindow(getWindowToken(), 0);
            }
        }
    }

    /** 挂载原版布局视图（LayoutInflater.inflate(..., false) 的产物）。 */
    public void attachOriginalLayout(View view) {
        addView(view, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
    }
}
