package com.termux.app.agent;

import android.content.Context;
import android.util.SparseArray;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;

import androidx.annotation.NonNull;
import androidx.viewpager.widget.PagerAdapter;
import androidx.viewpager.widget.ViewPager;

/**
 * 四屏横向分页宿主容器（冻结契约 D）。
 * <p>
 * 槽位顺序固定：
 * <ol>
 *     <li>0 = Agent 屏（{@link RustCanvasView} pageId=1）</li>
 *     <li>1 = Termux 原生终端容器（由 {@code TermuxActivity} 装入原始终端视图树）</li>
 *     <li>2 = 文件管理器屏（{@link RustCanvasView} pageId=3）</li>
 *     <li>3 = 浏览器面板屏（{@link RustCanvasView} pageId=4）</li>
 * </ol>
 * 复用项目已依赖的 {@link ViewPager} 实现横滑与切页；提供单页横滑锁定接口，
 * 供 Rust 侧在双栏文件页 / 代码块横滑等场景禁止外层切屏。
 */
public class AgentPagerHostView extends ViewPager {

    /** 槽位总数。 */
    public static final int SLOT_COUNT = 4;
    /** Agent 屏槽位。 */
    public static final int SLOT_AGENT = 0;
    /** 原生终端槽位。 */
    public static final int SLOT_TERMINAL = 1;
    /** 文件管理器槽位。 */
    public static final int SLOT_FILES = 2;
    /** 浏览器面板槽位。 */
    public static final int SLOT_BROWSER = 3;

    private final SparseArray<View> mSlotViews = new SparseArray<>(SLOT_COUNT);
    private final SparseArray<Boolean> mLockedSlots = new SparseArray<>(SLOT_COUNT);

    public AgentPagerHostView(Context context) {
        super(context);
        init();
    }

    public AgentPagerHostView(Context context, android.util.AttributeSet attrs) {
        super(context, attrs);
        init();
    }

    private void init() {
        setAdapter(new PagerAdapter() {
            @NonNull
            @Override
            public Object instantiateItem(@NonNull ViewGroup container, int position) {
                View view = mSlotViews.get(position);
                if (view == null) {
                    view = new View(container.getContext());
                }
                if (view.getParent() == null) {
                    container.addView(view, new ViewGroup.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
                }
                return view;
            }

            @Override
            public void destroyItem(@NonNull ViewGroup container, int position, @NonNull Object object) {
                if (object instanceof View) {
                    container.removeView((View) object);
                }
            }

            @Override
            public int getCount() {
                return SLOT_COUNT;
            }

            @Override
            public boolean isViewFromObject(@NonNull View view, @NonNull Object object) {
                return view == object;
            }
        });
    }

    /**
     * 装入指定槽位的视图。须在布局前调用。
     *
     * @param slot 槽位索引（0..3）
     * @param view 槽位视图
     */
    public void setSlotView(int slot, View view) {
        if (slot < 0 || slot >= SLOT_COUNT) return;
        mSlotViews.put(slot, view);
        mLockedSlots.put(slot, Boolean.FALSE);
    }

    /** 取指定槽位当前视图。 */
    public View getSlotView(int slot) {
        return mSlotViews.get(slot);
    }

    /**
     * 锁定 / 解锁某槽位的外层横滑切屏。锁定后该页只能通过顶栏导航入口切换。
     *
     * @param slot   槽位索引
     * @param locked 是否锁定
     */
    public void setPageInterceptLock(int slot, boolean locked) {
        if (slot < 0 || slot >= SLOT_COUNT) return;
        mLockedSlots.put(slot, locked);
    }

    /** 当前槽位是否被横滑锁定。 */
    public boolean isSlotLocked(int slot) {
        Boolean locked = mLockedSlots.get(slot);
        return locked != null && locked;
    }

    @Override
    public boolean onInterceptTouchEvent(MotionEvent event) {
        if (isSlotLocked(getCurrentItem())) {
            return false;
        }
        return super.onInterceptTouchEvent(event);
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        AgentNativeBridge.registerPagerHost(this);
    }

    @Override
    protected void onDetachedFromWindow() {
        AgentNativeBridge.unregisterPagerHost(this);
        super.onDetachedFromWindow();
    }

    /**
     * 切换到指定页。
     *
     * @param item       目标槽位
     * @param smoothScroll 是否平滑动画
     */
    public void setCurrentItem(int item, boolean smoothScroll) {
        if (item < 0 || item >= SLOT_COUNT) return;
        super.setCurrentItem(item, smoothScroll);
    }

    /**
     * 通知宿主页面附着 / 脱离（供 Activity onResume / onPause 同步给 Rust）。
     *
     * @param attached 是否附着且前台
     */
    public void notifyPageAttached(boolean attached) {
        AgentNativeBridge.nativeSetUiAttached(attached);
    }
}
