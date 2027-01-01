---
name: browser-automation
description: 内置 browser 工具自动化指南：DOM 快照定位元素、受控输入写法、批量翻页抓取、同源 fetch 取 JSON、console 调试与截图看图。
---

# 浏览器自动化指南（browser 工具）

`browser` 工具驱动内置 WebView 浏览器，默认后台静默运行，不打扰用户当前界面。所有动作都围绕一个标签页 `tabId` 进行：先 `open` 拿到标签，后续 `snapshot` / `eval` / `act` / `screenshot` / `console` 都带上同一个 `tabId`。

## 1. 基本工作流

`browser` 是单工具多动作，通过 `action` 区分：`open` / `snapshot` / `screenshot` / `eval` / `act` / `tabs` / `console`。除 `open`、`tabs list` 外，动作都要带上目标 `tabId`（由 `open` 返回，或用 `tabs list` 获取）。

1. `open`：打开或跳转 URL，返回 `tabId`、标题、URL。默认 `background=true`（后台静默）。
2. `snapshot`：获取当前页面的 DOM 结构快照，里面带元素引用编号（`ref`）。
3. `act`：用一批动作完成点击、填表、按键、滚动、等待、跳转。
4. `eval`：需要精确提取数据时，在页面上下文执行 JavaScript。
5. 需要用户自己看页面时，再用 `open` 并传 `background=false`。

```json
{ "action": "open", "url": "https://example.com", "background": true }
```

### 标签页管理（tabs）

`tabs` 用 `op` 子动作管理标签页：

- `list`：列出全部标签（`tabId`、标题、URL、是否活跃、是否忙碌）。
- `switch`：切换到指定 `tabId`。
- `close`：关闭指定 `tabId`，销毁对应 WebView 释放内存。

```json
{ "action": "tabs", "op": "list" }
{ "action": "tabs", "op": "switch", "tabId": "b1" }
{ "action": "tabs", "op": "close", "tabId": "b1" }
```

## 2. 读懂 DOM 快照（dom_outline）

快照里每个可交互元素一行，格式类似：

```
[e12] <button> "登录" @x,y
[e15] <input#email placeholder="邮箱"> value="..."
```

- `e12` 这样的编号就是后续动作的 `ref`，只在当前页面状态下有效。
- 页面刷新、SPA 路由跳转、列表异步加载后，旧 `ref` 可能失效。发现点不动或报元素找不到时，**先重新 `snapshot`**，不要硬猜编号。
- 快照超过 `maxChars` 会被截断（返回 `truncated=true`），这时用 `eval` 精准提取局部 DOM，或滚动后再 `snapshot`。

## 3. 批量交互动作（act）

`act` 接收一个动作数组，按顺序执行，任一步失败立即停止并返回已完成步数和错误原因。动作类型：

- `click`：点击元素，定位方式三选一：`ref`（快照编号）、`selector`（CSS 选择器）、`text`（可见文本）。
- `fill`：定位元素并填入 `value`。
- `press`：发送按键，如 `Enter`、`Escape`、`Tab`。
- `scroll`：`dy` 滚动像素（向下为正），或 `to: "top" | "bottom"` 滚到顶部/底部。
- `wait`：`ms` 固定等待毫秒，或 `selector` 等待某元素出现。
- `navigate`：跳转到指定 `url`。

示例：

```json
{
  "action": "act",
  "tabId": "b1",
  "actions": [
    { "action": "click", "ref": "e12" },
    { "action": "fill", "ref": "e15", "value": "user@example.com" },
    { "action": "press", "key": "Enter" }
  ]
}
```

### 受控输入（React/Vue 等框架）

填表时不要直接 `el.value = x` 就完事——受控组件的内部 state 不会因此更新。桥接层在 `fill` 时已经用原生 setter 写入并派发 `input` / `change` 事件来兼容框架；自己在 `eval` 里写填表逻辑时，也要走这个方式：先取原型上的原生 setter，赋值后手动派发事件。

## 4. 提取数据：优先 eval 精确提取

不要把整页 HTML 复制回来。需要某部分数据时，用 `eval` 写 JS 选择 DOM、拼成结构化结果：

```json
{
  "action": "eval",
  "tabId": "b1",
  "script": "Array.from(document.querySelectorAll('.item')).map(el => el.innerText.trim())"
}
```

- `awaitPromise` 默认 `true`：脚本可以返回 Promise，桥接层会等它 resolve。
- 返回值是 JSON 序列化结果；不可序列化（循环引用、Window 对象）会被安全字符串化兜底。
- 结果过长时会落盘：返回 `truncated=true` 和 `fullOutputPath`，用 `read` 工具读那个文件即可。

## 5. 同源 fetch 直接取 JSON（比点按钮快）

页面上下文里发同源请求会自动带上登录 Cookie，不需要模拟登录、点菜单。想拿某个接口数据时，直接在 `eval` 里 `fetch`：

```json
{
  "action": "eval",
  "tabId": "b1",
  "script": "fetch('/api/articles?page=1').then(r => r.json())"
}
```

跨域接口受页面自身 CORS 策略约束，和浏览器里手动访问一样。

## 6. 批量翻页抓取模板

常见做法：提取当前页 → 定位“下一页” → 点击或跳转 → 等待列表更新 → 继续。

- 多步连续动作用一个 `act` 批量发，减少来回轮次：先 `click` 下一页，再 `wait` 等待新列表选择器出现。
- 如果接口支持分页，优先在一个 `eval` 里 `Promise.all` 并发拉多页数据，比逐页点击快得多。
- 每页提取后先汇总成数组，避免在循环里反复回传大段 HTML。

## 7. 用 console 日志调试页面问题

页面脚本报错、接口报错时，先用 `console` 动作读取该标签最近的控制台 / 页面错误日志（新的在后），再判断是脚本错误还是网络问题：

```json
{ "action": "console", "tabId": "b1", "limit": 20 }
```

## 8. 截图与看图

- `screenshot` 返回图片文件路径（`width`、`height`、`bytes`），用 `read` 工具打开看图。
- `format` 可选 `jpeg`（默认，省空间）或 `png`。
- `fullPage=true` 截取整页，默认只截视口。
- `snapshot` 里也可以带 `includeScreenshot=true` 一并出一张页面截图。

## 9. 截断与大结果

- `eval`、`snapshot` 返回 `truncated` 字段：为 `true` 表示结果被截断；如果有 `fullOutputPath`，完整内容在那个文件里，用 `read` 分段读取。
- 截图永远是文件路径，不在工具结果里塞图片字节。

## 10. 人机验证不要绕过

遇到验证码、滑块、人机验证时，不要尝试暴力破解或自动绕过。把页面用 `background=false` 打开交给用户手动完成，等用户处理完再继续操作。

## 11. 常见坑

- SPA 跳转、异步渲染后 `ref` 失效：重新 `snapshot`。
- 元素在视口外或被隐藏：先 `scroll` 滚到可见区域再操作。
- 点击没反应：先 `console` 看有没有 JS 报错。
- 不同标签页上下文不共享，`eval`、`snapshot` 都要带正确的 `tabId`。
- 等待加载用 `wait`（等选择器），不要一味靠固定 `ms` 等待。
