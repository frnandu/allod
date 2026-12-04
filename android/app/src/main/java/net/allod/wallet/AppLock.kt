package net.allod.wallet

import android.content.Context
import android.os.Build
import android.os.SystemClock
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlin.coroutines.resume
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * Asks for the fingerprint (or face) or the screen lock before the app opens and/or before a
 * payment (Settings → Security). This guards against someone using the unlocked phone; it
 * does not encrypt anything with the unlock (see [SecureStore]).
 */
object AppLock {
    enum class Scope { APP_AND_PAYMENTS, PAYMENTS }

    /** After this long in the background the app asks again (scope [Scope.APP_AND_PAYMENTS]). */
    private const val GRACE_MS = 30_000L

    val enabled = MutableStateFlow(false)
    val scope = MutableStateFlow(Scope.PAYMENTS)

    /** Payments at or below [thresholdSats] go through without asking. */
    val thresholdOn = MutableStateFlow(false)
    val thresholdSats = MutableStateFlow(10_000L)

    /** The app is covered by the lock screen until the user unlocks. */
    val locked = MutableStateFlow(false)
    private var backgroundAt = 0L
    private var started = false

    private fun prefs(ctx: Context) = ctx.getSharedPreferences("settings", Context.MODE_PRIVATE)

    fun load(ctx: Context) {
        val p = prefs(ctx)
        enabled.value = p.getBoolean("lock_on", false)
        scope.value = runCatching { Scope.valueOf(p.getString("lock_scope", null)!!) }.getOrDefault(Scope.PAYMENTS)
        thresholdOn.value = p.getBoolean("lock_threshold_on", false)
        thresholdSats.value = p.getLong("lock_threshold_sats", 10_000L)
    }

    fun save(ctx: Context, on: Boolean, scope: Scope, thresholdOn: Boolean, thresholdSats: Long) {
        enabled.value = on
        this.scope.value = scope
        this.thresholdOn.value = thresholdOn
        this.thresholdSats.value = thresholdSats
        prefs(ctx).edit()
            .putBoolean("lock_on", on)
            .putString("lock_scope", scope.name)
            .putBoolean("lock_threshold_on", thresholdOn)
            .putLong("lock_threshold_sats", thresholdSats)
            .apply()
    }

    /** Strong biometrics or the screen lock; before Android 11 the library allows only weak + lock. */
    private fun authenticators(): Int =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) BIOMETRIC_STRONG or DEVICE_CREDENTIAL
        else BIOMETRIC_WEAK or DEVICE_CREDENTIAL

    /** Whether the phone has a screen lock (or enrolled biometrics) to ask for. */
    fun available(ctx: Context): Boolean =
        BiometricManager.from(ctx).canAuthenticate(authenticators()) == BiometricManager.BIOMETRIC_SUCCESS

    /**
     * Shows the system prompt; true once the user unlocked. False when cancelled, failed, or
     * the phone has no lock (then nothing can be confirmed, so nothing is allowed).
     */
    suspend fun authenticate(activity: FragmentActivity, title: String, subtitle: String? = null): Boolean {
        if (!available(activity)) return false
        return suspendCancellableCoroutine { cont ->
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (cont.isActive) cont.resume(true)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (cont.isActive) cont.resume(false)
                    }
                    // onAuthenticationFailed: one bad fingerprint; the prompt stays up for another try.
                },
            )
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .apply { subtitle?.let { setSubtitle(it) } }
                .setAllowedAuthenticators(authenticators())
                .build()
            prompt.authenticate(info)
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
        }
    }

    /** Whether paying `sats` (null: amount unknown) needs an unlock first. */
    fun paymentNeedsUnlock(sats: Long?): Boolean =
        enabled.value && (!thresholdOn.value || sats == null || sats > thresholdSats.value)

    private fun appNeedsUnlock() = enabled.value && scope.value == Scope.APP_AND_PAYMENTS

    /** Activity started: lock on the first start, and after more than 30 s in the background. */
    fun onStart() {
        val now = SystemClock.elapsedRealtime()
        if (appNeedsUnlock() && (!started || now - backgroundAt > GRACE_MS)) locked.value = true
        started = true
    }

    fun onStop() {
        backgroundAt = SystemClock.elapsedRealtime()
    }

    fun unlocked() {
        locked.value = false
    }
}
