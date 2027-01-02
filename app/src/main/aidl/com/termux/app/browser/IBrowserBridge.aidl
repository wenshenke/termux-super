package com.termux.app.browser;

import com.termux.app.browser.IBrowserEventCallback;

interface IBrowserBridge {
    String call(String method, String argsJson);
    void registerCallback(IBrowserEventCallback cb);
}
