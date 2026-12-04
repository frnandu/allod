package net.allod.wallet

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * The Donate box in Settings. The owner can close it for good, and it goes away by itself after
 * a donation; About keeps a quiet "Support Allod" row either way. It never comes back on its
 * own: updates already suggest a zap in "What's new".
 */
object Donate {
    const val ADDRESS = "sats@allod.me"
    private const val PREFS = "settings"
    private const val KEY_HIDDEN = "donate_hidden"
    private const val KEY_DONATED = "donate_count"

    /** True once closed or after a donation. */
    val hidden = MutableStateFlow(false)

    fun load(ctx: Context) {
        hidden.value = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_HIDDEN, false)
    }

    fun dismiss(ctx: Context) {
        hidden.value = true
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEY_HIDDEN, true).apply()
    }

    /** A payment to Allod's address: the Settings box, an app zap, or typed by hand. */
    fun isDonation(recipient: String?): Boolean = recipient?.contains(ADDRESS, ignoreCase = true) == true

    fun donated(ctx: Context) {
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        hidden.value = true
        prefs.edit().putBoolean(KEY_HIDDEN, true).putInt(KEY_DONATED, prefs.getInt(KEY_DONATED, 0) + 1).apply()
    }
}
