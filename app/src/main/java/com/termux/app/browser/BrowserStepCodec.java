package com.termux.app.browser;

/**
 * 纯函数：`act` 步骤的页面内 JS 片段与 JSON 信封拼装。
 * <p>
 * 不触碰 Android / UI 类型，可在无 Android 运行时的纯 JUnit 环境下直接覆盖。
 */
final class BrowserStepCodec {

    private BrowserStepCodec() {
    }

    /** 转义字符串内的反斜杠、双引号与换行，便于嵌入 JS 字符串字面量。 */
    static String escape(String input) {
        if (input == null) return "";
        return input.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n");
    }

    /** 生成轮询指定选择器是否存在的页面内脚本。 */
    static String waitSelectorJs(String selector) {
        return "(()=>{var el=document.querySelector(\"" + escape(selector) + "\");"
            + "return el?JSON.stringify({ok:true,found:true}):JSON.stringify({ok:false,found:false});})()";
    }

    /** 生成向当前焦点元素派发 KeyboardEvent 的页面内脚本（按键事件回退路径）。 */
    static String pressKeyJs(String key) {
        return "(()=>{var el=document.activeElement||document.body;"
            + "var opt={key:\"" + escape(key) + "\",bubbles:true,cancelable:true};"
            + "el.dispatchEvent(new KeyboardEvent('keydown',opt));"
            + "el.dispatchEvent(new KeyboardEvent('keyup',opt));"
            + "return JSON.stringify({ok:true});})()";
    }

    /** 拼装单步超时的错误信封：`{ok:false,error:{code:"timeout",message:...}}`。 */
    static String timeoutStep(String message) {
        return "{\"ok\":false,\"error\":{\"code\":\"timeout\",\"message\":\"" + escape(message) + "\"}}";
    }
}
