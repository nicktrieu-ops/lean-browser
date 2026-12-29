package dev.leanbrowser.browserview

import android.annotation.SuppressLint
import android.annotation.TargetApi
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.util.Log
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.doOnLayout
import androidx.webkit.ProfileStore
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.Executor
import kotlin.concurrent.thread
import kotlin.math.roundToInt

@InvokeArg
class NavigateArgs {
    lateinit var url: String
    var incognito: Boolean = false
    var script: String = ""
    var startScript: String = ""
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
class AskArgs {
    lateinit var script: String
}

@InvokeArg
class SaveVideoArgs {
    lateinit var video: String
    var audio: String? = null
    lateinit var name: String
}

@InvokeArg
class OpenVideoArgs {
    lateinit var place: String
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

private const val PRIVATE_PROFILE = "private-"

@TauriPlugin
class BrowserViewPlugin(first: Activity) : Plugin(first) {
    /** The app's window. Android replaces it when, for example, the font size changes. */
    private var activity = first
    private val content: FrameLayout
        get() = activity.findViewById(android.R.id.content)

    private var page: WebView? = null
    private var script = ""
    private var usesProxy = false

    /** Holds the cookies and files of the private tabs, and exists while there are any. */
    private var privateProfile: String? = null
    private var pageIsPrivate = false
    private var banner = AdBanner(activity)

    private val fullscreenClient = FullscreenClient()
    private val questions = Questions { activity }

    /** The back button leaves fullscreen, then goes back in the page, then leaves the app. */
    private val backCallback = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() {
            if (fullscreenClient.isShowing) fullscreenClient.onHideCustomView() else page?.goBack()
        }
    }

    override fun load(webView: WebView) {
        activity.runOnUiThread {
            keepClearOfSystemBars()
            deletePrivateProfiles()
        }
    }

    /** Android deletes a profile only when no page has used it since the app started. */
    private fun deletePrivateProfiles() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return
        val profiles = ProfileStore.getInstance()
        profiles.allProfileNames.filter { it.startsWith(PRIVATE_PROFILE) }.forEach {
            try {
                profiles.deleteProfile(it)
            } catch (e: IllegalStateException) {
                Log.w("LeanBrowser", "A private profile is still in use", e)
            }
        }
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
            if (args.incognito && !WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                invoke.reject("Private tabs need a newer Android System WebView. Update it in the Play Store.")
                return@runOnUiThread
            }
            script = args.script
            if (page != null && pageIsPrivate != args.incognito) closePage()
            pageIsPrivate = args.incognito
            val view = page ?: createPage(args.startScript).also { page = it }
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

    /** Closes the private page and deletes what the private pages kept. */
    @Command
    fun endPrivate(invoke: Invoke) {
        activity.runOnUiThread {
            val name = privateProfile
            privateProfile = null
            if (name == null) {
                invoke.resolve()
                return@runOnUiThread
            }
            val profile = ProfileStore.getInstance().getProfile(name)
            if (pageIsPrivate) {
                page?.clearCache(true)
                closePage()
            }
            profile?.webStorage?.deleteAllData()
            profile?.geolocationPermissions?.clearAll()
            // The next private tabs get another profile, and this one goes when the app starts again.
            if (profile == null) invoke.resolve()
            else profile.cookieManager.removeAllCookies { invoke.resolve() }
        }
    }

    /** Deletes what sites have kept, except for the private pages. */
    @Command
    fun clearData(invoke: Invoke) {
        activity.runOnUiThread {
            // The interface's own view shares its cache with the pages.
            val any = page?.takeIf { !pageIsPrivate } ?: WebView(activity)
            any.clearCache(true)
            if (any !== page) any.destroy()
            WebStorage.getInstance().deleteAllData()
            CookieManager.getInstance().removeAllCookies {
                CookieManager.getInstance().flush()
                invoke.resolve()
            }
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
        activity.runOnUiThread { invoke.resolve(JSObject().apply { put("url", page?.url) }) }
    }

    /** Runs a script in the page and returns its answer as JSON. */
    @Command
    fun ask(invoke: Invoke) {
        val args = invoke.parseArgs(AskArgs::class.java)
        activity.runOnUiThread {
            val answer = { json: String? -> invoke.resolve(JSObject().apply { put("json", json ?: "") }) }
            page?.evaluateJavascript(args.script) { answer(it) } ?: answer(null)
        }
    }

    @Command
    fun saveVideo(invoke: Invoke) {
        val args = invoke.parseArgs(SaveVideoArgs::class.java)
        // Copying a long video takes a while.
        thread {
            try {
                val place = VideoSaver.save(activity, File(args.video), args.audio?.let { File(it) }, args.name)
                invoke.resolve(JSObject().apply { put("place", place.toString()) })
            } catch (e: Exception) {
                invoke.reject("The video could not be saved: ${e.message ?: e}")
            }
        }
    }

    @Command
    fun openVideo(invoke: Invoke) {
        val place = Uri.parse(invoke.parseArgs(OpenVideoArgs::class.java).place)
        if (place.scheme != "content") {
            invoke.reject("The video is in ${place.path}")
            return
        }
        val view = Intent(Intent.ACTION_VIEW).setDataAndType(place, activity.contentResolver.getType(place))
        try {
            activity.startActivity(view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            invoke.resolve()
        } catch (_: ActivityNotFoundException) {
            invoke.reject("No app on this phone plays the video")
        }
    }

    @Command
    fun back(invoke: Invoke) = onPage(invoke) { it.goBack() }

    @Command
    fun forward(invoke: Invoke) = onPage(invoke) { it.goForward() }

    @Command
    fun reload(invoke: Invoke) = onPage(invoke) { it.reload() }

    override fun onPause(activity: AppCompatActivity) {
        page?.onPause()
    }

    override fun onResume(activity: AppCompatActivity) {
        if (activity !== this.activity) {
            Log.i("LeanBrowser", "The app has a new window")
            leaveWindow()
            this.activity = activity
            banner = AdBanner(activity)
            keepClearOfSystemBars()
        }
        page?.onResume()
    }

    override fun onDestroy(activity: AppCompatActivity) {
        if (activity === this.activity) leaveWindow()
    }

    private fun leaveWindow() {
        banner.remove()
        closePage()
    }

    private fun closePage() {
        if (fullscreenClient.isShowing) fullscreenClient.onHideCustomView()
        questions.close()
        page?.let {
            (it.parent as? ViewGroup)?.removeView(it)
            it.destroy()
        }
        page = null
        backCallback.remove()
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
    private fun createPage(startScript: String): WebView {
        val view = WebView(activity)
        if (pageIsPrivate) {
            // Before anything else, because a view that was used can't change its profile.
            val name = privateProfile ?: "$PRIVATE_PROFILE${System.currentTimeMillis()}".also { privateProfile = it }
            ProfileStore.getInstance().getOrCreateProfile(name)
            WebViewCompat.setProfile(view, name)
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
        keepPagesForGoingBack(view.settings)
        if (startScript.isNotEmpty() && WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(view, startScript, setOf("*"))
        }
        if (usesProxy) WebViewCompat.addDocumentStartJavaScript(view, BLOCK_WEBRTC, setOf("*"))
        view.webViewClient = PageClient()
        view.webChromeClient = fullscreenClient
        val cookies = if (pageIsPrivate) WebViewCompat.getProfile(view).cookieManager else CookieManager.getInstance()
        view.setDownloadListener { url, agent, disposition, type, _ ->
            questions.saveFile(url, agent, disposition, type, cookies.getCookie(url), usesProxy)
        }
        content.addView(view)
        // The callback added last is asked first, so this has to come after the UI's own.
        (activity as? AppCompatActivity)?.let {
            it.onBackPressedDispatcher.addCallback(it, backCallback)
        }
        return view
    }

    /** Going back then shows the page as it was, without loading it again. Off by default in a WebView. */
    private fun keepPagesForGoingBack(settings: WebSettings) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.BACK_FORWARD_CACHE)) {
            WebSettingsCompat.setBackForwardCacheEnabled(settings, true)
        }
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

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            // Going back to a page that was kept does not start it again.
            address = url
            updateBackCallback()
        }

        @TargetApi(Build.VERSION_CODES.O)
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail) =
            Restart.after(view, detail)

        private fun inject(view: WebView) {
            if (script.isNotEmpty()) view.evaluateJavascript(script, null)
        }
    }

    /** Videos in fullscreen, choosing files, the camera and the microphone, which a plain WebView does not do. */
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

        override fun onShowFileChooser(
            view: WebView,
            chosen: ValueCallback<Array<Uri>?>,
            params: FileChooserParams
        ): Boolean = questions.chooseFiles(params, chosen)

        override fun onPermissionRequest(request: PermissionRequest) = questions.allow(request)

        override fun onPermissionRequestCanceled(request: PermissionRequest) = questions.close()

        override fun onHideCustomView() {
            fullscreen?.let { content.removeView(it) }
            fullscreen = null
            callback?.onCustomViewHidden()
            callback = null
            updateBackCallback()
        }
    }
}
