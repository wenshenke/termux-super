package com.termux.app.browser;

import org.junit.Assert;
import org.junit.Test;

/**
 * 纯 JUnit 覆盖 {@link BrowserStepCodec}：不依赖 Android / Robolectric 运行时。
 */
public class BrowserStepCodecTest {

    @Test
    public void escapeHandlesNullAndSpecialCharacters() {
        Assert.assertEquals("", BrowserStepCodec.escape(null));
        Assert.assertEquals("plain", BrowserStepCodec.escape("plain"));
        Assert.assertEquals("\\\"", BrowserStepCodec.escape("\""));
        Assert.assertEquals("\\\\", BrowserStepCodec.escape("\\"));
        Assert.assertEquals("a\\nb", BrowserStepCodec.escape("a\nb"));
    }

    @Test
    public void timeoutStepCarriesTimeoutCodeAndEscapesMessage() {
        String step = BrowserStepCodec.timeoutStep("等待选择器 \"x\" 超时");
        Assert.assertTrue(step.contains("\"ok\":false"));
        Assert.assertTrue(step.contains("\"code\":\"timeout\""));
        Assert.assertTrue(step.contains("\\\"x\\\""));
    }

    @Test
    public void waitSelectorJsQueriesGivenSelector() {
        String js = BrowserStepCodec.waitSelectorJs("form input[name=\"q\"]");
        Assert.assertTrue(js.contains("document.querySelector("));
        Assert.assertTrue(js.contains("form input[name=\\\"q\\\"]"));
        Assert.assertTrue(js.contains("\"found\":true"));
    }

    @Test
    public void pressKeyJsDispatchesKeyboardEventToActiveElement() {
        String js = BrowserStepCodec.pressKeyJs("Enter");
        Assert.assertTrue(js.contains("document.activeElement"));
        Assert.assertTrue(js.contains("KeyboardEvent('keydown'"));
        Assert.assertTrue(js.contains("KeyboardEvent('keyup'"));
        Assert.assertTrue(js.contains("\"Enter\""));
    }
}
