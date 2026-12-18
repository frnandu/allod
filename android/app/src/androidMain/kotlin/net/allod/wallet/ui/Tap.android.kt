package net.allod.wallet.ui

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.ContextWrapper
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.nfc.NfcAdapter
import android.nfc.Tag
import android.nfc.cardemulation.CardEmulation
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import net.allod.wallet.Context
import net.allod.wallet.LocalContext
import net.allod.wallet.TapService
import net.allod.wallet.TapTag
import net.allod.wallet.Wallets
import net.allod.wallet.pay.tapped

private tailrec fun Context.activity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activity()
    else -> null
}

/** Whether the phone has `feature` and NFC is on; follows the switch. */
@Composable
private fun rememberNfc(feature: String): Nfc {
    val ctx = LocalContext.current
    val adapter = remember {
        if (ctx.packageManager.hasSystemFeature(feature)) NfcAdapter.getDefaultAdapter(ctx) else null
    } ?: return Nfc.NONE
    var on by remember { mutableStateOf(adapter.isEnabled) }
    DisposableEffect(adapter) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                on = intent.getIntExtra(NfcAdapter.EXTRA_ADAPTER_STATE, NfcAdapter.STATE_OFF) == NfcAdapter.STATE_ON
            }
        }
        val filter = IntentFilter(NfcAdapter.ACTION_ADAPTER_STATE_CHANGED)
        ContextCompat.registerReceiver(ctx, receiver, filter, ContextCompat.RECEIVER_EXPORTED)
        on = adapter.isEnabled
        onDispose { ctx.unregisterReceiver(receiver) }
    }
    return if (on) Nfc.ON else Nfc.OFF
}

@Composable
actual fun rememberTapToReceive(link: String?, onRead: () -> Unit): Nfc {
    val nfc = rememberNfc(PackageManager.FEATURE_NFC_HOST_CARD_EMULATION)
    val activity = LocalContext.current.activity()
    val read by rememberUpdatedState(onRead)
    if (nfc == Nfc.ON && link != null && activity != null) {
        LifecycleResumeEffect(link, activity) {
            val adapter = NfcAdapter.getDefaultAdapter(activity)
            TapTag.show(link) { read() }
            attempt("Tap to receive") {
                // Other wallets may offer a tag too: while this screen is open, ours is the one.
                CardEmulation.getInstance(adapter).setPreferredService(activity, ComponentName(activity, TapService::class.java))
            }
            // Only be read: otherwise this phone may read the other one first. Before Android 15
            // there is no way to ask for that, and the two phones take turns.
            if (Build.VERSION.SDK_INT >= 35) attempt("Tap to receive") {
                adapter.setDiscoveryTechnology(activity, NfcAdapter.FLAG_READER_DISABLE, NfcAdapter.FLAG_LISTEN_KEEP)
            }
            onPauseOrDispose {
                TapTag.hide()
                attempt("Tap to receive") { CardEmulation.getInstance(adapter).unsetPreferredService(activity) }
                if (Build.VERSION.SDK_INT >= 35) attempt("Tap to receive") { adapter.resetDiscoveryTechnology(activity) }
            }
        }
    }
    return nfc
}

@Composable
actual fun rememberTapToPay(active: Boolean, onError: (String) -> Unit, onResult: (String) -> Unit): Nfc {
    val nfc = rememberNfc(PackageManager.FEATURE_NFC)
    val activity = LocalContext.current.activity()
    val error by rememberUpdatedState(onError)
    val result by rememberUpdatedState(onResult)
    if (nfc == Nfc.ON && active && activity != null) {
        DisposableEffect(activity) {
            val listener = TapReader.Listener({ error(it) }, { result(it) })
            TapReader.add(activity, listener)
            onDispose { TapReader.remove(activity, listener) }
        }
    }
    return nfc
}

actual fun openNfcSettings(ctx: Context) {
    runCatching { ctx.startActivity(Intent(Settings.ACTION_NFC_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/** NFC calls fail when the phone's NFC service restarts; the QR code still works then. */
private fun attempt(what: String, call: () -> Unit) {
    runCatching(call).onFailure { Wallets.log("$what over NFC failed: ${it.message}") }
}

/**
 * Android's reader mode, which the activity has once: it stays on from one screen to the next
 * (both are shown while one fades into the other), so that a phone still held there is not read
 * as a new one. Android turns it off while the activity is not in front.
 */
private object TapReader : NfcAdapter.ReaderCallback {
    class Listener(val onError: (String) -> Unit, val onResult: (String) -> Unit)

    private val listeners = ArrayList<Listener>()
    private val main = Handler(Looper.getMainLooper())
    private const val TAGS = NfcAdapter.FLAG_READER_NFC_A or NfcAdapter.FLAG_READER_NFC_B or
        NfcAdapter.FLAG_READER_NFC_F or NfcAdapter.FLAG_READER_NFC_V

    fun add(activity: Activity, listener: Listener) {
        listeners += listener
        if (listeners.size == 1) attempt("Tap to pay") { NfcAdapter.getDefaultAdapter(activity).enableReaderMode(activity, this, TAGS, null) }
    }

    fun remove(activity: Activity, listener: Listener) {
        listeners -= listener
        if (listeners.isEmpty()) attempt("Tap to pay") { NfcAdapter.getDefaultAdapter(activity).disableReaderMode(activity) }
    }

    /** On a thread of Android's, which has read the tag's NDEF message already. */
    override fun onTagDiscovered(tag: Tag) {
        val message = android.nfc.tech.Ndef.get(tag)?.cachedNdefMessage
        val text = message?.let { tapped(it.toByteArray()) }
        main.post {
            val listener = listeners.lastOrNull() ?: return@post
            if (text != null) listener.onResult(text)
            else listener.onError("Nothing to pay was read. Hold the phones together a little longer, with the code to be paid open on the other one.")
        }
    }
}
