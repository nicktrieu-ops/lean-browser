package dev.leanbrowser.browserview

import android.annotation.TargetApi
import android.app.ActivityManager
import android.app.ActivityManager.RunningAppProcessInfo
import android.content.Intent
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebView

/**
 * Opens the app again after a page has crashed. Android runs the page and the interface in one
 * process, so both are gone then, and without this the app would close. The interface has saved the
 * open tabs. `.cargo/config.toml` makes the interface's web view call this too.
 */
object Restart {
    /** A page that crashes sooner than this could make the app start over and over. */
    private const val MIN_MILLIS = 30_000L

    /** Whether the web view may go on without its process. False lets Android end the app. */
    @JvmStatic
    @TargetApi(Build.VERSION_CODES.O)
    fun after(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        val state = RunningAppProcessInfo().also(ActivityManager::getMyMemoryState)
        val inFront = state.importance == RunningAppProcessInfo.IMPORTANCE_FOREGROUND
        val age = SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime()
        val restart = inFront && age >= MIN_MILLIS
        Log.w("LeanBrowser", "The pages' process ended, crashed: ${detail.didCrash()}, restarting: $restart")
        if (!restart) return false
        val app = view.context.applicationContext
        val launch = app.packageManager.getLaunchIntentForPackage(app.packageName) ?: return false
        app.startActivity(Intent.makeRestartActivityTask(launch.component))
        Process.killProcess(Process.myPid())
        return true
    }
}
