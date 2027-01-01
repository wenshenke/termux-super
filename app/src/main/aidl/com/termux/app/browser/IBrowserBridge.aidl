// Browser 桥接 AIDL：主进程 ↔ :browser 进程。
package com.termux.app.browser;

import com.termux.app.browser.IBrowserBridgeCallback;

/**
 * :browser 进程对外暴露的同步桥接接口。
 */
interface IBrowserBridge {

    /**
     * 同步调用浏览器方法，返回统一 JSON 信封。
     *
     * @param method  方法名（open / tabs_list / eval / snapshot / act / screenshot 等）
     * @param argsJson 参数 JSON；无参数传 "{}"
     * @return JSON：{"ok":true,"data":{...}} 或 {"ok":false,"error":{...}}
     */
    String call(String method, String argsJson);

    /**
     * 注册 / 解绑事件回调。
     *
     * @param cb 回调实现；传 {@code null} 解绑
     */
    void setCallback(IBrowserBridgeCallback cb);
}
