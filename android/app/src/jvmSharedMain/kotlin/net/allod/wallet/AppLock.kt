package net.allod.wallet

import kotlinx.coroutines.flow.MutableStateFlow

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

    private fun prefs(ctx: Context) = ctx.prefs("settings")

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

    /** Whether the device has a lock (or enrolled biometrics) to ask for. */
    fun available(ctx: Context): Boolean = DeviceUnlock.available(ctx)

    /**
     * Shows the system prompt; true once the user unlocked. False when cancelled, failed, or
     * the device has no lock (then nothing can be confirmed, so nothing is allowed).
     */
    suspend fun authenticate(ctx: Context, title: String, subtitle: String? = null): Boolean {
        if (!available(ctx)) return false
        return DeviceUnlock.authenticate(ctx, title, subtitle)
    }

    /** Whether paying `sats` (null: amount unknown) needs an unlock first. */
    fun paymentNeedsUnlock(sats: Long?): Boolean =
        enabled.value && (!thresholdOn.value || sats == null || sats > thresholdSats.value)

    private fun appNeedsUnlock() = enabled.value && scope.value == Scope.APP_AND_PAYMENTS

    /** Activity started: lock on the first start, and after more than 30 s in the background. */
    fun onStart() {
        val now = DeviceUnlock.elapsedMs()
        if (appNeedsUnlock() && (!started || now - backgroundAt > GRACE_MS)) locked.value = true
        started = true
    }

    fun onStop() {
        backgroundAt = DeviceUnlock.elapsedMs()
    }

    fun unlocked() {
        locked.value = false
    }
}
