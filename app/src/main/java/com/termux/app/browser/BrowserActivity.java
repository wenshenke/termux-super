package com.termux.app.browser;

import android.app.Activity;
import android.graphics.Color;
import android.os.Bundle;
import android.view.Gravity;
import android.widget.TextView;

/**
 * Placeholder activity for the browser screen in the {@code :browser} process.
 * M0 draws a plain dark placeholder; the WebView screen lands in a later milestone.
 */
public class BrowserActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView placeholder = new TextView(this);
        placeholder.setBackgroundColor(Color.parseColor("#101418"));
        placeholder.setText("浏览器（M2）");
        placeholder.setTextColor(Color.parseColor("#E8ECF0"));
        placeholder.setGravity(Gravity.CENTER);
        setContentView(placeholder);
    }
}
