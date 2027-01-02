package com.termux.shell.shell;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.app.Activity;
import android.content.Context;
import android.content.res.Configuration;
import android.view.LayoutInflater;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewConfiguration;
import android.view.Window;
import android.view.WindowInsets;
import android.view.animation.PathInterpolator;

import com.termux.shell.ShellHost;
import com.termux.shell.core.Tokens;
import com.termux.shell.pages.AgentPageView;
import com.termux.shell.pages.BrowserPageView;
import com.termux.shell.pages.FilesPageView;

/**
 * 四屏宿主容器：固定顺序 0 Agent / 1 Termux / 2 文件 / 3 浏览器。
 * 自绘水平分页拖拽 + 结算；非当前屏 INVISIBLE 并阻断 Termux 槽位焦点；切换浮层覆盖在最上层。
 */
public class FourScreenHost extends ViewGroup {

    private final ScreenHostControl control;
    private final ScreenSummaryProvider summaryProvider;
    private final TermuxSlotContainer termuxSlot;
    private final ScreenSwitcherOverlay switcher;

    private final int touchSlop;
    private final float edge24;

    private int currentIndex = 0;
    private float scrollOffset = 0f;
    private boolean dragging;
    private float downX;
    private float downY;
    private ValueAnimator scrollAnimator;

    public FourScreenHost(Context context, int termuxLayoutId) {
        super(context);

        touchSlop = ViewConfiguration.get(context).getScaledTouchSlop();
        edge24 = 24f * context.getResources().getDisplayMetrics().density;

        control = new ScreenHostControl() {
            @Override
            public void openSwitcher() {
                showSwitcher();
            }

            @Override
            public void selectScreen(int index) {
                FourScreenHost.this.selectScreen(index, true);
            }

            @Override
            public int currentScreen() {
                return getCurrentScreen();
            }
        };

        summaryProvider = new ScreenSummaryProvider() {
            @Override
            public String summaryFor(int screenIndex) {
                switch (screenIndex) {
                    case 0:
                        return ShellHost.environmentStatusText();
                    case 1:
                        return "Termux";
                    case 2:
                        return "文件";
                    case 3:
                        return "浏览器";
                    default:
                        return "";
                }
            }
        };

        AgentPageView agentPage = new AgentPageView(context, control);

        termuxSlot = new TermuxSlotContainer(context);
        termuxSlot.setContentDescription("screen=termux");
        View originalLayout = LayoutInflater.from(context).inflate(termuxLayoutId, termuxSlot, false);
        termuxSlot.attachOriginalLayout(originalLayout);

        FilesPageView filesPage = new FilesPageView(context, control);
        BrowserPageView browserPage = new BrowserPageView(context, control);

        switcher = new ScreenSwitcherOverlay(context, control, summaryProvider);

        addView(agentPage);
        addView(termuxSlot);
        addView(filesPage);
        addView(browserPage);
        addView(switcher);
    }

    public int getCurrentScreen() {
        return currentIndex;
    }

    public void showSwitcher() {
        switcher.show();
    }

    /** 切换到指定屏；animate=false 时直接落点（用于初始屏）。 */
    public void selectScreen(int index, boolean animate) {
        if (index < 0) {
            index = 0;
        }
        if (index > 3) {
            index = 3;
        }
        int previous = currentIndex;
        currentIndex = index;

        if (getWidth() <= 0) {
            applyScreenState();
            ShellHost.onHostScreenSelected(index);
            return;
        }

        float target = index * getWidth();
        if (animate && previous != index) {
            cancelAnimator();
            // 动画期间保留来源屏可见，结算后再统一收敛可见性。
            for (int i = 0; i < 4; i++) {
                getChildAt(i).setVisibility((i == index || i == previous) ? VISIBLE : INVISIBLE);
            }
            termuxSlot.setActive(index == 1);
            updateStatusBarAppearance();
            scrollAnimator = ValueAnimator.ofFloat(scrollOffset, target);
            scrollAnimator.setDuration(Tokens.ANIM_SCREEN_MS);
            scrollAnimator.setInterpolator(new PathInterpolator(0.2f, 0f, 0f, 1f));
            scrollAnimator.addUpdateListener(new ValueAnimator.AnimatorUpdateListener() {
                @Override
                public void onAnimationUpdate(ValueAnimator animation) {
                    scrollOffset = (float) animation.getAnimatedValue();
                    requestLayout();
                }
            });
            scrollAnimator.addListener(new AnimatorListenerAdapter() {
                @Override
                public void onAnimationEnd(Animator animation) {
                    scrollAnimator = null;
                    scrollOffset = currentIndex * getWidth();
                    applyScreenState();
                    requestLayout();
                }
            });
            scrollAnimator.start();
        } else {
            cancelAnimator();
            scrollOffset = target;
            applyScreenState();
            requestLayout();
        }
        ShellHost.onHostScreenSelected(index);
    }

    private void cancelAnimator() {
        if (scrollAnimator != null) {
            ValueAnimator animator = scrollAnimator;
            scrollAnimator = null;
            animator.removeAllListeners();
            animator.cancel();
        }
    }

    private void applyScreenState() {
        for (int i = 0; i < 4; i++) {
            getChildAt(i).setVisibility(i == currentIndex ? VISIBLE : INVISIBLE);
        }
        termuxSlot.setActive(currentIndex == 1);
        updateStatusBarAppearance();
    }

    /**
     * 状态栏图标明暗：第 2 屏（原版终端，黑底）用浅色图标；其余屏浅色主题下用深色图标。
     * 主题为 windowTranslucentStatus，内容延伸到状态栏下方，由 dispatchApplyWindowInsets 为页面加内边距。
     */
    private void updateStatusBarAppearance() {
        Context context = getContext();
        if (!(context instanceof Activity)) {
            return;
        }
        Window window = ((Activity) context).getWindow();
        if (window == null) {
            return;
        }
        View decor = window.getDecorView();
        int uiMode = context.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        boolean lightTheme = uiMode != Configuration.UI_MODE_NIGHT_YES;
        boolean darkIcons = currentIndex != 1 && lightTheme;
        int flags = decor.getSystemUiVisibility();
        if (darkIcons) {
            flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
        } else {
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
        }
        decor.setSystemUiVisibility(flags);
    }

    @Override
    public WindowInsets dispatchApplyWindowInsets(WindowInsets insets) {
        int top = insets.getSystemWindowInsetTop();
        int bottom = insets.getSystemWindowInsetBottom();
        // 第 2 屏原版布局根自带 fitsSystemWindows，由它自己处理；其余自绘屏按内边距避让系统栏。
        for (int i = 0; i < 4; i++) {
            View child = getChildAt(i);
            if (i == 1) {
                child.setPadding(0, 0, 0, 0);
            } else {
                child.setPadding(0, top, 0, bottom);
            }
        }
        return super.dispatchApplyWindowInsets(insets);
    }

    private int targetIndexFor(float dx) {
        float width = getWidth();
        int target;
        if (dx < -width * 0.25f) {
            target = currentIndex + 1;
        } else if (dx > width * 0.25f) {
            target = currentIndex - 1;
        } else {
            target = currentIndex;
        }
        if (target < 0) {
            target = 0;
        }
        if (target > 3) {
            target = 3;
        }
        return target;
    }

    @Override
    protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
        int width = MeasureSpec.getSize(widthMeasureSpec);
        int height = MeasureSpec.getSize(heightMeasureSpec);
        for (int i = 0; i < getChildCount(); i++) {
            getChildAt(i).measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY));
        }
        setMeasuredDimension(width, height);
    }

    @Override
    protected void onLayout(boolean changed, int l, int t, int r, int b) {
        int width = getWidth();
        int height = getHeight();
        if (!dragging && scrollAnimator == null && Math.abs(scrollOffset - currentIndex * width) > 0.5f) {
            scrollOffset = currentIndex * width;
        }
        for (int i = 0; i < 4; i++) {
            View child = getChildAt(i);
            int left = i * width - Math.round(scrollOffset);
            child.layout(left, 0, left + width, height);
        }
        switcher.layout(0, 0, width, height);
    }

    @Override
    public boolean onInterceptTouchEvent(MotionEvent event) {
        if (switcher.isShowing()) {
            return false;
        }
        switch (event.getAction()) {
            case MotionEvent.ACTION_DOWN:
                downX = event.getX();
                downY = event.getY();
                dragging = false;
                return false;
            case MotionEvent.ACTION_MOVE: {
                float dx = event.getX() - downX;
                float dy = event.getY() - downY;
                if (Math.abs(dx) > touchSlop && Math.abs(dx) > Math.abs(dy)) {
                    // 第 2 屏左边缘 24dp 归原版抽屉，不拦截
                    if (currentIndex == 1 && downX < edge24) {
                        return false;
                    }
                    dragging = true;
                    return true;
                }
                return false;
            }
            default:
                return false;
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (switcher.isShowing()) {
            return false;
        }
        switch (event.getAction()) {
            case MotionEvent.ACTION_DOWN:
                downX = event.getX();
                downY = event.getY();
                dragging = false;
                return true;
            case MotionEvent.ACTION_MOVE: {
                float dx = event.getX() - downX;
                float dy = event.getY() - downY;
                if (!dragging && Math.abs(dx) > touchSlop && Math.abs(dx) > Math.abs(dy)) {
                    if (currentIndex == 1 && downX < edge24) {
                        return false;
                    }
                    dragging = true;
                }
                if (dragging) {
                    float width = getWidth();
                    float newOffset = currentIndex * width - dx;
                    newOffset = Math.max(0f, Math.min(3 * width, newOffset));
                    scrollOffset = newOffset;
                    int target = targetIndexFor(dx);
                    if (target != currentIndex) {
                        getChildAt(target).setVisibility(VISIBLE);
                    }
                    requestLayout();
                }
                return true;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL: {
                if (dragging) {
                    float dx = event.getX() - downX;
                    selectScreen(targetIndexFor(dx), true);
                }
                dragging = false;
                return true;
            }
            default:
                return super.onTouchEvent(event);
        }
    }

    @Override
    protected void onDetachedFromWindow() {
        cancelAnimator();
        ShellHost.onHostDetached(this);
        super.onDetachedFromWindow();
    }
}
