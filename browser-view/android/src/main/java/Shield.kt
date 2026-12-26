package dev.leanbrowser.browserview

import android.webkit.WebResourceResponse
import java.io.ByteArrayInputStream

/** The ad blocker, which lives in the app's Rust library (`src-tauri/src/shield/android.rs`). */
object Shield {
    @JvmStatic
    private external fun blocks(url: String, page: String, accept: String): Boolean

    /** The empty answer to a request for an ad or a tracker, or null to let it through. */
    fun answer(url: String, page: String, accept: String): WebResourceResponse? {
        if (!blocks(url, page, accept)) return null
        val headers = mapOf("Access-Control-Allow-Origin" to "*")
        return WebResourceResponse(
            "text/plain", "utf-8", 403, "Blocked", headers, ByteArrayInputStream(ByteArray(0))
        )
    }
}
