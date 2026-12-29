package dev.leanbrowser.browserview

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient.FileChooserParams
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts

/** What a page needs an answer for: files to send, a file to save, and the camera and microphone. */
class Questions(private val activity: () -> Activity) {
    private var dialog: AlertDialog? = null

    /** Closes the open question, which counts as a no. */
    fun close() {
        dialog?.cancel()
        dialog = null
    }

    fun chooseFiles(params: FileChooserParams, chosen: ValueCallback<Array<Uri>?>): Boolean {
        val intent = params.createIntent()
        if (params.mode == FileChooserParams.MODE_OPEN_MULTIPLE) {
            intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        try {
            launch(ActivityResultContracts.StartActivityForResult(), intent) { result ->
                // parseResult only knows about one file.
                val several = result.data?.clipData?.takeIf { result.resultCode == Activity.RESULT_OK }
                chosen.onReceiveValue(
                    if (several != null) Array(several.itemCount) { several.getItemAt(it).uri }
                    else FileChooserParams.parseResult(result.resultCode, result.data)
                )
            }
        } catch (_: ActivityNotFoundException) {
            say("No app on this phone can choose files")
            return false
        }
        return true
    }

    /** Asks about the site, and then Android asks about the app if it has not yet. */
    fun allow(request: PermissionRequest) {
        val wanted = request.resources.mapNotNull {
            when (it) {
                PermissionRequest.RESOURCE_VIDEO_CAPTURE -> it to Manifest.permission.CAMERA
                PermissionRequest.RESOURCE_AUDIO_CAPTURE -> it to Manifest.permission.RECORD_AUDIO
                else -> null
            }
        }.toMap()
        if (wanted.isEmpty()) {
            request.deny()
            return
        }
        val names = wanted.keys.joinToString(" and ") {
            if (it == PermissionRequest.RESOURCE_VIDEO_CAPTURE) "camera" else "microphone"
        }
        ask("Let ${request.origin.host} use your $names?", "Allow", no = { request.deny() }) {
            launch(ActivityResultContracts.RequestMultiplePermissions(), wanted.values.toTypedArray()) { answers ->
                val granted = wanted.filterValues { answers[it] == true }.keys
                if (granted.isEmpty()) {
                    say("Android does not let LeanBrowser use the $names. You can change that in Android's settings.")
                    request.deny()
                } else {
                    request.grant(granted.toTypedArray())
                }
            }
        }
    }

    /** Saves a file to the Downloads folder. Asks first, because a page can start this by itself. */
    fun saveFile(url: String, agent: String, disposition: String?, type: String?, cookies: String?, usesProxy: Boolean) {
        if (!URLUtil.isNetworkUrl(url)) {
            say("This kind of file can't be saved here")
            return
        }
        // Android's download service goes around the VPN, and would show the site the real address.
        if (usesProxy) {
            say("Turn the VPN off to save files")
            return
        }
        val name = URLUtil.guessFileName(url, disposition, type)
        ask("Save $name from ${Uri.parse(url).host}?", "Save") {
            val request = DownloadManager.Request(Uri.parse(url))
                .setTitle(name)
                .setMimeType(type)
                .addRequestHeader("User-Agent", agent)
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            if (cookies != null) request.addRequestHeader("Cookie", cookies)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                request.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
            } else {
                // Without asking for a permission, older versions only let the app use its own folder.
                request.setDestinationInExternalFilesDir(activity(), Environment.DIRECTORY_DOWNLOADS, name)
            }
            val downloads = activity().getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            try {
                downloads.enqueue(request)
                say("Saving $name")
            } catch (e: RuntimeException) {
                // Android's download service can be switched off, and some phones refuse the folder.
                say("The file could not be saved: ${e.message ?: e}")
            }
        }
    }

    private fun ask(question: String, yes: String, no: () -> Unit = {}, then: () -> Unit) {
        close()
        dialog = AlertDialog.Builder(activity())
            .setMessage(question)
            .setPositiveButton(yes) { _, _ ->
                // Closing it later would still count as a no.
                dialog = null
                then()
            }
            .setNegativeButton("Don't") { asked, _ -> asked.cancel() }
            .setOnCancelListener { no() }
            .show()
    }

    /** Opens a screen of another app or of Android, and hands over its answer. */
    private fun <I, O> launch(contract: ActivityResultContract<I, O>, input: I, answer: (O) -> Unit) {
        lateinit var launcher: ActivityResultLauncher<I>
        launcher = (activity() as ComponentActivity).activityResultRegistry
            .register("browser-view-${NEXT++}", contract) {
                launcher.unregister()
                answer(it)
            }
        launcher.launch(input)
    }

    private fun say(text: String) = Toast.makeText(activity(), text, Toast.LENGTH_LONG).show()

    private companion object {
        var NEXT = 0
    }
}
