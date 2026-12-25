package dev.leanbrowser.browserview

import android.app.Activity
import android.util.Log
import android.view.ViewGroup
import com.google.android.libraries.ads.mobile.sdk.MobileAds
import com.google.android.libraries.ads.mobile.sdk.banner.AdSize
import com.google.android.libraries.ads.mobile.sdk.banner.AdView
import com.google.android.libraries.ads.mobile.sdk.banner.BannerAd
import com.google.android.libraries.ads.mobile.sdk.banner.BannerAdRequest
import com.google.android.libraries.ads.mobile.sdk.common.AdLoadCallback
import com.google.android.libraries.ads.mobile.sdk.common.LoadAdError
import com.google.android.libraries.ads.mobile.sdk.initialization.InitializationConfig
import com.google.android.ump.ConsentInformation
import com.google.android.ump.ConsentRequestParameters
import com.google.android.ump.UserMessagingPlatform
import kotlin.concurrent.thread

private const val TEST_UNITS = "ca-app-pub-3940256099942544/"

/** One small AdMob banner. Use on the main thread. */
class AdBanner(private val activity: Activity) {
    companion object {
        const val WIDTH = 320.0
        const val HEIGHT = 50.0
    }

    /** The banner, once an ad has loaded and until [remove] is called. */
    var view: AdView? = null
        private set
    private var pending: ((Boolean) -> Unit)? = null
    /** Counts up so that a load that was given up does not carry on. */
    private var attempt = 0

    private val consent: ConsentInformation
        get() = UserMessagingPlatform.getConsentInformation(activity)

    /** Whether the user must be able to change their ad privacy choices. */
    val needsPrivacyOptions: Boolean
        get() = consent.privacyOptionsRequirementStatus ==
            ConsentInformation.PrivacyOptionsRequirementStatus.REQUIRED

    /** Loads an ad, after asking for consent where that is needed. */
    fun load(appId: String, unitId: String, done: (Boolean) -> Unit) {
        remove()
        pending = done
        val current = attempt
        askConsent(unitId) { allowed ->
            if (current != attempt) return@askConsent
            if (!allowed) return@askConsent finish(false)
            thread {
                MobileAds.initialize(activity, InitializationConfig.Builder(appId).build()) {}
                activity.runOnUiThread { if (current == attempt) request(unitId, current) }
            }
        }
    }

    fun remove() {
        attempt++
        view?.let {
            (it.parent as? ViewGroup)?.removeView(it)
            it.destroy()
        }
        view = null
        finish(false)
    }

    fun showPrivacyOptions(done: () -> Unit) {
        UserMessagingPlatform.showPrivacyOptionsForm(activity) { done() }
    }

    private fun askConsent(unitId: String, done: (Boolean) -> Unit) {
        // Google's test ads need no consent, and have no form to ask for it.
        if (unitId.startsWith(TEST_UNITS)) return done(true)
        val parameters = ConsentRequestParameters.Builder().build()
        consent.requestConsentInfoUpdate(activity, parameters, {
            UserMessagingPlatform.loadAndShowConsentFormIfRequired(activity) {
                done(consent.canRequestAds())
            }
        }, { done(consent.canRequestAds()) })
    }

    private fun request(unitId: String, current: Int) {
        val banner = AdView(activity)
        val request = BannerAdRequest.Builder(unitId, AdSize.BANNER).build()
        // The answer arrives on a background thread.
        fun answer(loaded: Boolean) = activity.runOnUiThread {
            if (current != attempt) {
                banner.destroy()
            } else if (loaded) {
                view = banner
                finish(true)
            } else {
                finish(false)
            }
        }
        banner.loadAd(request, object : AdLoadCallback<BannerAd> {
            override fun onAdLoaded(ad: BannerAd) = answer(true)

            override fun onAdFailedToLoad(adError: LoadAdError) {
                Log.i("LeanBrowser", "No AdMob ad: $adError")
                answer(false)
            }
        })
    }

    private fun finish(loaded: Boolean) {
        val done = pending
        pending = null
        done?.invoke(loaded)
    }
}
