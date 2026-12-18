package net.allod.wallet

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.SharedPreferences
import android.os.Build
import android.os.SystemClock
import android.util.Log
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine
import me.allod.R
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

actual typealias Context = android.content.Context

actual val LocalContext: ProvidableCompositionLocal<Context> get() = androidx.compose.ui.platform.LocalContext

actual val appContext: Context get() = Wallets.app

actual val platformKind = PlatformKind.ANDROID

actual fun platformLog(msg: String) {
    Log.i("Allod", msg)
}

actual fun deviceName(): String = Build.MODEL

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        NotifyChannel.create(this)
        loadApp(this)
    }
}

/** SharedPreferences behind the shared [Prefs]. */
private class AndroidPrefs(private val p: SharedPreferences) : Prefs {
    override fun getString(key: String, def: String?) = p.getString(key, def)
    override fun getBoolean(key: String, def: Boolean) = p.getBoolean(key, def)
    override fun getLong(key: String, def: Long) = p.getLong(key, def)
    override fun getInt(key: String, def: Int) = p.getInt(key, def)
    override fun getStringSet(key: String, def: Set<String>?): Set<String>? = p.getStringSet(key, def)
    override fun contains(key: String) = p.contains(key)
    override fun edit(): Prefs.Editor = Editor(p.edit())

    private class Editor(private val e: SharedPreferences.Editor) : Prefs.Editor {
        override fun putString(key: String, value: String?) = apply { e.putString(key, value) }
        override fun putBoolean(key: String, value: Boolean) = apply { e.putBoolean(key, value) }
        override fun putLong(key: String, value: Long) = apply { e.putLong(key, value) }
        override fun putInt(key: String, value: Int) = apply { e.putInt(key, value) }
        override fun putStringSet(key: String, value: Set<String>?) = apply { e.putStringSet(key, value) }
        override fun remove(key: String) = apply { e.remove(key) }
        override fun clear() = apply { e.clear() }
        override fun apply() = e.apply()
        override fun commit() = e.commit()
    }
}

actual fun Context.prefs(name: String): Prefs =
    AndroidPrefs(applicationContext.getSharedPreferences(name, android.content.Context.MODE_PRIVATE))

actual object DeviceUnlock {
    /** Strong biometrics or the screen lock; before Android 11 the library allows only weak + lock. */
    private fun authenticators(): Int =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) BIOMETRIC_STRONG or DEVICE_CREDENTIAL
        else BIOMETRIC_WEAK or DEVICE_CREDENTIAL

    actual fun available(ctx: Context): Boolean =
        BiometricManager.from(ctx).canAuthenticate(authenticators()) == BiometricManager.BIOMETRIC_SUCCESS

    /** The system prompt (BiometricPrompt needs the FragmentActivity the UI runs in). */
    actual suspend fun authenticate(ctx: Context, title: String, subtitle: String?): Boolean {
        val activity = ctx as? FragmentActivity ?: return false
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

    actual fun elapsedMs(): Long = SystemClock.elapsedRealtime()
}

actual object PushDistributors {
    actual val supported = true
    actual fun list(c: Context): List<String> = UnifiedPush.getDistributors(c)

    actual fun label(c: Context, pkg: String): String = runCatching {
        val pm = c.packageManager
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    actual fun saved(c: Context): String? = UnifiedPush.getSavedDistributor(c)
    actual fun save(c: Context, pkg: String) = UnifiedPush.saveDistributor(c, pkg)
    actual fun acked(c: Context): String? = UnifiedPush.getAckDistributor(c)
    actual fun register(c: Context, instance: String, vapid: String) = UnifiedPush.register(c, instance, null, vapid)

    actual fun unregister(c: Context, instance: String?) {
        if (instance == null) UnifiedPush.unregister(c) else UnifiedPush.unregister(c, instance)
    }
}

/** Receives UnifiedPush events from the distributor app (for example ntfy). */
class PushReceiverService : PushService() {
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) =
        Push.onEndpoint(applicationContext, instance, endpoint.url, endpoint.pubKeySet?.pubKey, endpoint.pubKeySet?.auth)

    override fun onMessage(message: PushMessage, instance: String) {
        Wallets.log("Push received (${message.content.size} bytes, decrypted=${message.decrypted})")
        if (!message.decrypted) return
        onPushMessage(applicationContext, instance, message.content)
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) = Push.onFailed(instance, reason.toString())

    override fun onUnregistered(instance: String) = Push.onUnregistered(instance)
}

object NotifyChannel {
    const val CHANNEL = "payments"
    const val EXTRA_WALLET = "wallet_id"

    fun create(ctx: Context) {
        val channel = NotificationChannel(CHANNEL, "Payments", NotificationManager.IMPORTANCE_HIGH)
        ctx.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }
}

actual object Notifier {
    /** Shows a NWC push payload: `{event_id, notification_type, notification}`. */
    actual fun showPayment(ctx: Context, walletId: String, payload: JSONObject) {
        val (title, body) = paymentNotificationText(walletId, payload)
        val open = PendingIntent.getActivity(
            ctx,
            walletId.hashCode(),
            Intent(ctx, MainActivity::class.java).putExtra(NotifyChannel.EXTRA_WALLET, walletId),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val notification = NotificationCompat.Builder(ctx, NotifyChannel.CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(open)
            .setAutoCancel(true)
            .build()
        // The event id identifies the payment, so a repeated push replaces its notification.
        val id = payload.optString("event_id").hashCode()
        val manager = NotificationManagerCompat.from(ctx)
        if (!manager.areNotificationsEnabled()) {
            Wallets.log("Notification not shown: notifications are disabled for this app")
            return
        }
        runCatching { manager.notify(id, notification) }
            .onSuccess { Wallets.log("Notification shown: $title") }
            .onFailure { Wallets.log("Notification not shown: ${it.message}") }
    }
}

actual fun simCountry(): String? = runCatching {
    (Wallets.app.getSystemService(android.content.Context.TELEPHONY_SERVICE) as? android.telephony.TelephonyManager)?.simCountryIso
}.getOrNull()?.takeIf { it.length == 2 }?.uppercase(java.util.Locale.ROOT)
