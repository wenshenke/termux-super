// Browser 事件回调（oneway，非阻塞）。
package com.termux.app.browser;

/**
 * :browser 进程 → 主进程 事件回调。
 */
interface IBrowserBridgeCallback {

    /**
     * 浏览器事件。
     *
     * @param eventJson 事件 JSON，形如 {"type":"tab_created",...}
     */
    oneway void onBrowserEvent(String eventJson);
}
