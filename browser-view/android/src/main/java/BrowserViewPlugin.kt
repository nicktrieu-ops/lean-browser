package dev.leanbrowser.browserview

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.os.Build
import android.util.Log
import android.view.View
import android.view.ViewGroup
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.OnBackPressedCallback
import androidx.annotation.RequiresApi
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.doOnLayout
import androidx.lifecycle.Lifecycle
import androidx.webkit.ProfileStore
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.Executor
import kotlin.math.roundToInt

@InvokeArg
class NavigateArgs {
    lateinit var url: String
    var script: String = ""
    var x: Double = 0.0
    var y: Double = 0.0
    var width: Double = 0.0
    var height: Double = 0.0
}

@InvokeArg
class SetBoundsArgs {
    var visible: Boolean = false
    var x: Double = 0.0
    var y: Double = 0.0
    var width: Double = 0.0
    var height: Double = 0.0
}

@InvokeArg
class SetProxyArgs {
    var port: Int = 0
}

@InvokeArg
class LoadBannerArgs {
    lateinit var appId: String
    lateinit var unitId: String
}

/** WebRTC finds its own way to other computers, past any proxy, and shows them the real address. */
private const val BLOCK_WEBRTC = """
for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "WebTransport"]) {
  if (name in window) Object.defineProperty(window, name, { value: undefined });
}"""

/** Holds the cookies of the pages, apart from the interface, so that each has its own process. */
private const val PAGES_PROFILE = "pages"

private const val STOPPED = """<!DOCTYPE html><meta name="viewport" content="width=device-width">
<title>Page stopped</title>
<body style="margin:0;height:100vh;display:grid;place-content:center;text-align:center;background:#18181b;color:#e4e4e7;font:16px sans-serif">
<p>This page stopped working.<p>Reload it to try again."""

@TauriPlugin
class BrowserViewPlugin(private val activity: Activity) : Plugin(activity) {
    private val content: FrameLayout
        get() = activity.findViewById(android.R.id.content)

    private var page: WebView? = null
    private var script = ""
    private var usesProxy = false

    /** The address of a page that Android ended, until it opens again. */
    private var stopped: String? = null
    private val banner = AdBanner(activity)

    private val fullscreenClient = FullscreenClient()

    /** The back button leaves fullscreen, then goes back in the page, then leaves the app. */
    private val backCallback = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() {
            if (fullscreenClient.isShowing) fullscreenClient.onHideCustomView() else page?.goBack()
        }
    }

    override fun load(webView: WebView) {
        activity.runOnUiThread { keepClearOfSystemBars() }
    }

    /** Keeps the UI and the page out from under the status bar, navigation bar and keyboard. */
    private fun keepClearOfSystemBars() {
        val chrome = Color.rgb(0x18, 0x18, 0x1b)
        activity.window.decorView.setBackgroundColor(chrome)
        content.setBackgroundColor(chrome)
        WindowCompat.setDecorFitsSystemWindows(activity.window, false)
        WindowCompat.getInsetsController(activity.window, content).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
        ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or
                    WindowInsetsCompat.Type.displayCutout() or
                    WindowInsetsCompat.Type.ime()
            )
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            WindowInsetsCompat.CONSUMED
        }
        ViewCompat.requestApplyInsets(content)
    }

    @Command
    fun navigate(invoke: Invoke) {
        val args = invoke.parseArgs(NavigateArgs::class.java)
        activity.runOnUiThread {
            script = args.script
            stopped = null
            val view = page ?: createPage().also { page = it }
            place(view, args.x, args.y, args.width, args.height)
            setVisible(true)
            // A new view has no size until Android lays it out, and the page would start at 0 x 0.
            if (view.width > 0) view.loadUrl(args.url) else view.doOnLayout { view.loadUrl(args.url) }
            invoke.resolve()
        }
    }

    @Command
    fun setBounds(invoke: Invoke) {
        val args = invoke.parseArgs(SetBoundsArgs::class.java)
        activity.runOnUiThread {
            page?.let {
                if (args.visible) place(it, args.x, args.y, args.width, args.height)
                setVisible(args.visible)
            }
            invoke.resolve()
        }
    }

    /** The proxy applies to all web views of the app. The UI loads nothing from the network. */
    @Command
    fun setProxy(invoke: Invoke) {
        val port = invoke.parseArgs(SetProxyArgs::class.java).port
        activity.runOnUiThread {
            val supported = WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE) &&
                WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
            if (!supported) {
                if (port == 0) invoke.resolve()
                else invoke.reject("The VPN needs a newer Android System WebView. Update it in the Play Store.")
                return@runOnUiThread
            }
            closePage()
            usesProxy = port != 0
            // Google's ads do not go through the proxy, and would see the real address.
            if (usesProxy) banner.remove()
            val executor = Executor { it.run() }
            val done = Runnable { invoke.resolve() }
            if (usesProxy) {
                val config = ProxyConfig.Builder().addProxyRule("socks5://127.0.0.1:$port").build()
                ProxyController.getInstance().setProxyOverride(config, executor, done)
            } else {
                ProxyController.getInstance().clearProxyOverride(executor, done)
            }
        }
    }

    @Command
    fun loadBanner(invoke: Invoke) {
        val args = invoke.parseArgs(LoadBannerArgs::class.java)
        activity.runOnUiThread {
            val done = { loaded: Boolean ->
                invoke.resolve(JSObject().apply {
                    put("loaded", loaded)
                    put("privacyOptions", banner.needsPrivacyOptions)
                })
            }
            if (usesProxy) done(false) else banner.load(args.appId, args.unitId, done)
        }
    }

    /** Centers the banner in the ad strip. */
    @Command
    fun placeBanner(invoke: Invoke) {
        val args = invoke.parseArgs(SetBoundsArgs::class.java)
        activity.runOnUiThread {
            banner.view?.let {
                if (it.parent == null) content.addView(it, 1) // Over the UI, under fullscreen videos.
                val x = args.x + (args.width - AdBanner.WIDTH) / 2
                val y = args.y + (args.height - AdBanner.HEIGHT) / 2
                place(it, x, y, AdBanner.WIDTH, AdBanner.HEIGHT)
                it.visibility = if (args.visible) View.VISIBLE else View.GONE
                if (args.visible) Log.i("LeanBrowser", "AdMob ad shown at $x, $y")
            }
            invoke.resolve()
        }
    }

    @Command
    fun showAdPrivacy(invoke: Invoke) {
        activity.runOnUiThread { banner.showPrivacyOptions { invoke.resolve() } }
    }

    @Command
    fun hide(invoke: Invoke) = onPage(invoke) { setVisible(false) }

    @Command
    fun url(invoke: Invoke) {
        activity.runOnUiThread { invoke.resolve(JSObject().apply { put("url", page?.url ?: stopped) }) }
    }

    @Command
    fun back(invoke: Invoke) = onPage(invoke) { it.goBack() }

    @Command
    fun forward(invoke: Invoke) = onPage(invoke) { it.goForward() }

    @Command
    fun reload(invoke: Invoke) = onPage(invoke) { if (!openStopped()) it.reload() }

    override fun onPause(activity: AppCompatActivity) {
        page?.onPause()
    }

    override fun onResume(activity: AppCompatActivity) {
        page?.onResume()
        // A page that ended after a crash says so, and this one is still empty.
        if (page?.url == null) openStopped()
    }

    override fun onDestroy(activity: AppCompatActivity) {
        banner.remove()
        closePage()
    }

    private fun closePage() {
        if (fullscreenClient.isShowing) fullscreenClient.onHideCustomView()
        page?.let {
            (it.parent as? ViewGroup)?.removeView(it)
            it.destroy()
        }
        page = null
        stopped = null
        backCallback.remove()
    }

    private fun openStopped(): Boolean {
        val url = stopped ?: return false
        stopped = null
        page?.loadUrl(url)
        return true
    }

    private fun onPage(invoke: Invoke, action: (WebView) -> Unit) {
        activity.runOnUiThread {
            page?.let(action)
            invoke.resolve()
        }
    }

    private fun setVisible(visible: Boolean) {
        page?.visibility = if (visible) View.VISIBLE else View.GONE
        updateBackCallback()
    }

    private fun updateBackCallback() {
        backCallback.isEnabled = fullscreenClient.isShowing ||
            page?.let { it.visibility == View.VISIBLE && it.canGoBack() } == true
    }

    /** Bounds arrive in CSS pixels, which are density-independent pixels on Android. */
    private fun place(view: View, x: Double, y: Double, width: Double, height: Double) {
        val density = activity.resources.displayMetrics.density
        fun px(value: Double) = (value * density).roundToInt()
        view.layoutParams = FrameLayout.LayoutParams(px(width), px(height)).apply {
            leftMargin = px(x)
            topMargin = px(y)
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun createPage(): WebView {
        val view = WebView(activity)
        // A profile has a process of its own. In the interface's, a crash would end the whole app.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            ProfileStore.getInstance().getOrCreateProfile(PAGES_PROFILE)
            WebViewCompat.setProfile(view, PAGES_PROFILE)
        }
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            useWideViewPort = true
            loadWithOverviewMode = true
            builtInZoomControls = true
            displayZoomControls = false
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        }
        if (usesProxy) WebViewCompat.addDocumentStartJavaScript(view, BLOCK_WEBRTC, setOf("*"))
        view.webViewClient = PageClient()
        view.webChromeClient = fullscreenClient
        content.addView(view)
        // The callback added last is asked first, so this has to come after the UI's own.
        (activity as? AppCompatActivity)?.let {
            it.onBackPressedDispatcher.addCallback(it, backCallback)
        }
        return view
    }

    private inner class PageClient : WebViewClient() {
        /** The address of the page, for the thread that asks about requests. */
        @Volatile
        private var address = ""

        override fun shouldInterceptRequest(
            view: WebView,
            request: WebResourceRequest
        ): WebResourceResponse? {
            val url = request.url.toString()
            if (request.isForMainFrame) {
                address = url
                return null
            }
            return Shield.answer(url, address, request.requestHeaders["Accept"] ?: "")
        }

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            when (request.url.scheme?.lowercase()) {
                "http", "https", "about", "data", "blob" -> return false
                "mailto", "tel", "sms", "geo" -> if (request.hasGesture()) {
                    try {
                        activity.startActivity(Intent(Intent.ACTION_VIEW, request.url))
                    } catch (_: ActivityNotFoundException) {
                        // No app for this kind of link.
                    }
                }
            }
            return true
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            address = url
            inject(view)
        }

        override fun onPageFinished(view: WebView, url: String) = inject(view)

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) =
            updateBackCallback()

        /** The page's process crashed, or Android ended it for its memory. The view can't be used again. */
        @RequiresApi(Build.VERSION_CODES.O)
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            Log.w("LeanBrowser", "The page's process ended, crashed: ${detail.didCrash()}")
            if (view !== page) return true
            val url = address
            val bounds = view.layoutParams
            val visibility = view.visibility
            closePage()
            page = createPage().also {
                it.layoutParams = bounds
                it.visibility = visibility
            }
            stopped = url
            val inFront = (activity as? AppCompatActivity)
                ?.lifecycle?.currentState?.isAtLeast(Lifecycle.State.RESUMED) == true
            // Opening a page that crashes could go on forever, so that is up to the user.
            if (detail.didCrash()) page?.loadDataWithBaseURL(url, STOPPED, "text/html", "utf-8", url)
            else if (inFront) openStopped()
            return true
        }

        private fun inject(view: WebView) {
            if (script.isNotEmpty()) view.evaluateJavascript(script, null)
        }
    }

    /** Lets videos go fullscreen, which a plain WebView does not do. */
    private inner class FullscreenClient : WebChromeClient() {
        private var fullscreen: View? = null
        private var callback: CustomViewCallback? = null

        val isShowing: Boolean
            get() = fullscreen != null

        override fun onShowCustomView(view: View, callback: CustomViewCallback) {
            if (fullscreen != null) {
                callback.onCustomViewHidden()
                return
            }
            fullscreen = view
            this.callback = callback
            view.setBackgroundColor(Color.BLACK)
            content.addView(
                view,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT
                )
            )
            updateBackCallback()
        }

        override fun onHideCustomView() {
            fullscreen?.let { content.removeView(it) }
            fullscreen = null
            callback?.onCustomViewHidden()
            callback = null
            updateBackCallback()
        }
    }
}
