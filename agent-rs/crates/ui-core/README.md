# ui-core

纯 Rust 自绘 UI 引擎。零 Android / JNI / 系统模板 widget 依赖：所有界面由本 crate 在一个
[`Canvas`](src/canvas.rs)（tiny-skia 光栅面）上栅格化，用 taffy 做弹性布局，cosmic-text + swash
排版文本，手势 / 动画 / 帧调度全部确定性、可注入时钟。供 `ui-pages`（消息流、四屏容器、设置等）
与 `android-shell`（把像素缓冲 blit 到 `android.graphics.Bitmap`）共同使用。

## 模块一览

| 模块 | 职责 |
| --- | --- |
| [`theme`](src/theme.rs) | ViaCore 设计令牌：浅/深 [`ColorTokens`](src/theme.rs)、[`Dimensions`](src/theme.rs) 间距/圆角/线高/触控尺寸、[`Typography`](src/theme.rs) 字阶、[`Motion`](src/theme.rs) 时长与 cubic-bezier(0.2,0,0,1) 缓动、6 个低饱和强调色板；由 [`ThemeMode`](src/theme.rs) + [`UiPrefs`](src/prefs.rs) 派生 [`Theme`](src/theme.rs)。 |
| [`prefs`](src/prefs.rs) | `ui-prefs.json` 全字段（§11.4）。serde camelCase、容忍缺字段/忽略未知字段；原子写（tmp + rename），损坏回退默认并备份 `.bak`。 |
| [`canvas`](src/canvas.rs) | 封装 `tiny_skia::Pixmap`（RGBA 预乘）。矩形/圆角矩形/圆/线/路径填充与描边、线性渐变、抗锯齿、clip 栈、RGBA8 图像 blit、PNG 编码/落盘、原始像素访问。 |
| [`geometry`](src/geometry.rs) | 纯值类型 [`Color`](src/geometry.rs) / [`Point`](src/geometry.rs) / [`Size`](src/geometry.rs) / [`Rect`](src/geometry.rs)，`f32`；`#RGB/#RRGGBB/#RRGGBBAA` 与 `rgba(...)` 解析。 |
| [`text`](src/text/mod.rs) | [`FontStore`](src/text/mod.rs)（扫描系统字体目录 + 自定义/等宽路径，空字体库不 panic）、[`TextLayout`](src/text/mod.rs)（排版、测量、命中测试、光标/选区矩形、字形混合）、[`EmojiFallback`](src/text/mod.rs) trait、[`WrapMode`](src/text/mod.rs)。 |
| [`text::markdown`](src/text/markdown.rs) | pulldown-cmark → 块/span 模型：标题层级、粗体、斜体、删除线、列表（有序序号/层级）、引用、行内代码胶囊、围栏代码块（语言标签 + 可复制标记）、分隔线。 |
| [`editor`](src/editor.rs) | 编辑器状态：缓冲、光标/选区、IME 组合串（setComposingText / commitText / deleteSurroundingText / finishComposing）、撤销/重做、复制/剪切/粘贴、回车、500ms 光标闪烁；按 grapheme/码点安全删除 emoji 与组合字符。 |
| [`layout`](src/layout.rs) | taffy [`LayoutTree`](src/layout.rs) 包装：节点样式工厂（行/列、gap、padding、margin、固定/百分比尺寸、flex、对齐、绝对定位、文本 measure 闭包），计算每个节点相对根的 [`LayoutBox`](src/layout.rs)。 |
| [`gesture`](src/gesture.rs) | [`GestureRecognizer`](src/gesture.rs) 状态机（tap / 双击 / 长按 500ms·8dp / pan 8dp 阈值 + 速度追踪 / fling）、[`FlingAnimator`](src/gesture.rs) 摩擦衰减、[`ScrollableState`](src/gesture.rs) 钳制/回弹桥接、`disallow_intercept` 嵌套拦截标志；时钟可注入以便确定性测试。 |
| [`icons`](src/icons.rs) | 42 枚手写 24×24 矢量图标目录，路径由构造器生成 `tiny_skia::Path`，圆头圆角连接，默认 1.75 描边。 |
| [`frame`](src/frame.rs) | [`FrameScheduler`](src/frame.rs) 脏标记/脏区合并、动画列表与完成回调、流式 30fps / 动画 60fps 节流、静态空闲零绘制。 |
| [`widgets`](src/widgets/mod.rs) | 全自绘组件：Button、Capsule/Chip、ChipGroup、InputCapsule、Toggle、SegmentedControl、ScrollView、ListView 虚拟化、Popover/BottomSheet、Toast、ProgressBar、Divider、ThinkingBlock、StatusDot。 |

## 给 ui-pages 的稳定 API

页面层通常按以下顺序使用：

1. **偏好与主题**：`UiPrefs::load(path)` → `Theme::derive(mode, system_is_dark, &prefs)`。
2. **文本**：`FontStore::new()`（按需 `add_font_file`）→ `store.layout_text(text, &style, max_width, WrapMode::Word)` 得到 [`TextLayout`](src/text/mod.rs)；`layout.measure()` 用于布局测量，`layout.draw(store, canvas, x, y, color, None)` 绘制，`hit_test / cursor_rect / selection_rects` 供选中与光标。
3. **布局**：`LayoutTree::new()` → `add_node / add_leaf(style, Some(measure_fn))` → `compute(root, avail_w, avail_h)` → `box_of(node)` 拿绝对矩形。
4. **绘制**：各 `widgets::draw_*` 接收 `&Canvas, Rect, &Theme, &UiPrefs, state, …`；状态结构（`ButtonState`、`ToggleState`、`SegmentedControl`、`ScrollViewState`、`ToastState`、`ProgressState`、`ThinkingBlockState`、`InputCapsule`）由页面持有。
5. **手势**：把 `TouchEvent` 喂给 `GestureRecognizer::handle`，返回 [`Gesture`](src/gesture.rs) 枚举；滚动用 `ScrollableState::apply_delta / start_fling / advance_fling`。
6. **帧调度**：改动后 `FrameScheduler::request_redraw()`（或 `request_redraw_rect`），`request_animation(now_ms, duration_ms, cb)`，每帧 `tick(now_ms) -> bool` 决定是否重绘。
7. **Markdown**：`MarkdownDoc::parse(src)`，遍历 `blocks`，用 `block_text_style(block)` 取默认字阶。

### 关键类型导出

- 几何：`Color, Point, Size, Rect, ColorParseError`
- 主题：`Theme, ThemeMode, ColorTokens, Dimensions, Typography, Motion, ACCENT_PRESETS, AccentPreset`
- 偏好：`UiPrefs`
- 画布：`Canvas, Paint, PaintKind`
- 文本：`FontStore, TextLayout, TextStyle, WrapMode, EmojiFallback`；`markdown::{MarkdownDoc, MarkdownBlock, BlockKind, TextSpan, block_text_style}`
- 编辑器：`TextEditorState, ComposingRange`
- 布局：`LayoutTree, LayoutBox, MeasureFn, styles`
- 手势：`GestureRecognizer, Gesture, GestureConfig, TouchEvent, TouchPoint, TouchPhase, FlingAnimator, ScrollableState`
- 图标：`Icon, draw_icon, build_path, icon_path_bounds`
- 帧：`FrameScheduler, FRAME_INTERVAL_30FPS, FRAME_INTERVAL_60FPS`
- 组件：`widgets` 命名空间下全部组件状态与 `draw_*` / hit 辅助函数。

## 给 android-shell 的 blit 接口

shell 只需要拿原始像素缓冲交给系统 Bitmap：

- `Canvas::new(w, h)` 或 `Canvas::resize(w, h)` 分配面；
- `canvas.pixels()` → `&[u8]`，RGBA、非预乘语义按 `Color` 约定写入；长度 = `width * height * 4`；
- `Canvas::stride()` = `width * 4`（每行字节数）；`Canvas::width() / height()` 给出尺寸；
- 需要就地改动时用 `pixels_mut()`；保存快照可 `encode_png()` / `save_png(path)`。

> 注意：`pixels()` 读出的是 tiny-skia 预乘缓冲。若直接喂给一个按非预乘解释的目标，先按预乘规则解乘；本 crate 内部绘制一律走预乘路径。

## 环境与假设

- 离线、确定性：测试时钟可注入（`advance(dt_ms)` / 显式 `now_ms`），不依赖网络。
- 字体：首次初始化扫描 `/system/fonts`、`/usr/share/fonts`、`/usr/local/share/fonts`；若环境无任何字体，文本排版降级为零宽/占位，字形相关断言跳过，不会 panic。仓库不打包字体。
- 依赖：`taffy 0.5`、`tiny-skia 0.11`、`cosmic-text 0.12`、`pulldown-cmark 0.12`、`serde`/`serde_json`、`thiserror`、`tracing`、`unicode-segmentation`、`png`。
- 不访问 agent-protocol 协议层；消息事件结构由 ui-pages 映射。

## 测试与门禁

```bash
cargo test -p ui-core -j 2
cargo clippy -p ui-core --all-targets -- -D warnings
cargo fmt --all
```

覆盖：令牌精确值、偏好默认/往返/损坏回退、画布离屏冒烟、弹性布局（行/列/gap/padding/百分比/绝对定位/文本 measure）、排版命中、编辑器组合输入/emoji/撤销重做、手势状态机与 fling、图标路径非空且在界内、帧节流与脏区、Markdown 块类型。
