package dev.dioxus.main

import android.app.Activity
import android.os.Bundle
import android.widget.FrameLayout
import org.linebender.android.rustview.WinitView

class MainActivity : Activity() {
    companion object {
        init {
            System.loadLibrary("main")
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val view = WinitView(this)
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
