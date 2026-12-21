package dev.dioxus.main

import android.app.Activity
import android.content.Context
import android.os.Bundle
import android.widget.FrameLayout
import org.linebender.android.rustview.RustView

class BrowserView(context: Context) : RustView(context) {
    protected external override fun newViewPeer(context: Context): Long
}

class MainActivity : Activity() {
    companion object {
        init {
            System.loadLibrary("main")
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val view = BrowserView(this)
        view.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT,
        )
        view.isFocusable = true
        view.isFocusableInTouchMode = true
        val layout = FrameLayout(this)
        layout.addView(view)
        setContentView(layout)
        view.requestFocus()
    }
}
