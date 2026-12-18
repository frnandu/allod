package net.allod.wallet

import androidx.compose.runtime.ProvidableCompositionLocal
import org.json.JSONObject

/**
 * The platform the app runs on: Android's `Context` there, a single desktop context on the
 * desktop. Shared code only passes it on to the functions below and to the platform's actuals.
 */
expect abstract class Context

/** The context of the running UI (Android's `LocalContext`). */
expect val LocalContext: ProvidableCompositionLocal<Context>

/** The app-wide context, once the app has started. */
expect val appContext: Context

/**
 * Small key-value settings, by name (`settings`, `wallets`, ...): Android's SharedPreferences
 * there, a JSON file per name in the desktop's config folder. Same calls as SharedPreferences.
 */
interface Prefs {
    fun getString(key: String, def: String?): String?
    fun getBoolean(key: String, def: Boolean): Boolean
    fun getLong(key: String, def: Long): Long
    fun getInt(key: String, def: Int): Int
    fun getStringSet(key: String, def: Set<String>?): Set<String>?
    fun contains(key: String): Boolean
    fun edit(): Editor

    interface Editor {
        fun putString(key: String, value: String?): Editor
        fun putBoolean(key: String, value: Boolean): Editor
        fun putLong(key: String, value: Long): Editor
        fun putInt(key: String, value: Int): Editor
        fun putStringSet(key: String, value: Set<String>?): Editor
        fun remove(key: String): Editor
        fun clear(): Editor

        /** Writes in the background. */
        fun apply()

        /** Writes now; true once on disk. */
        fun commit(): Boolean
    }
}

expect fun Context.prefs(name: String): Prefs

/** Which platform this is, for the few places that differ in wording or features. */
enum class PlatformKind { ANDROID, DESKTOP }

expect val platformKind: PlatformKind

/** A log line for the platform's log (logcat, stderr). */
expect fun platformLog(msg: String)

/** A short name for this device, shown in the wallet next to its push registration. */
expect fun deviceName(): String

/**
 * The country of the phone's SIM card ("PL"), or null without one. Only used on the phone, to
 * write the euro the way that country does; needs no permission.
 */
expect fun simCountry(): String?

/**
 * Encrypts small secrets (the saved wallets, whose links hold the connection keys) at rest.
 * Android: a key in the Android Keystore (StrongBox where present). Desktop: a key file only
 * the user can read, next to the settings.
 */
expect object SecureStore {
    /** `vN:` + base64(iv ‖ ciphertext). */
    fun encrypt(plain: String): String
    fun decrypt(stored: String): String

    /** Encrypted with an older key: re-encrypt with [encrypt], then [deleteOldKey]. */
    fun isOld(stored: String): Boolean
    fun deleteOldKey()

    /** Where the key lives, in words, for Settings → Security. */
    fun levelLabel(): String
}

/**
 * The device unlock (fingerprint, face or screen lock) before payments, on platforms that have
 * one. Desktop: none, so the lock settings are not offered there.
 */
expect object DeviceUnlock {
    fun available(ctx: Context): Boolean

    /** True once the user unlocked; false when cancelled or there is nothing to ask for. */
    suspend fun authenticate(ctx: Context, title: String, subtitle: String?): Boolean

    /** A monotonic clock in milliseconds. */
    fun elapsedMs(): Long
}

/**
 * Push notifications from the wallet service (UnifiedPush on Android). The desktop has no
 * distributor: [supported] is false and wallets are not registered there.
 */
expect object PushDistributors {
    val supported: Boolean
    fun list(c: Context): List<String>
    fun label(c: Context, pkg: String): String
    fun saved(c: Context): String?
    fun save(c: Context, pkg: String)
    fun acked(c: Context): String?
    fun register(c: Context, instance: String, vapid: String)
    fun unregister(c: Context, instance: String?)
}

/** Shows a payment notification for a NWC push payload. */
expect object Notifier {
    fun showPayment(ctx: Context, walletId: String, payload: JSONObject)
}
