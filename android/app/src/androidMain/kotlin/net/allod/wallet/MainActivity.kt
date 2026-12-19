package net.allod.wallet

import android.content.Intent
import android.graphics.Color
import android.nfc.NfcAdapter
import android.os.Build
import android.os.Bundle
import androidx.fragment.app.FragmentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import net.allod.wallet.ui.AllodTheme
import net.allod.wallet.ui.AppRoot
import net.allod.wallet.ui.handleIncomingLink
import net.allod.wallet.ui.Nav

/** A FragmentActivity: the system unlock prompt (BiometricPrompt) needs one. */
class MainActivity : FragmentActivity() {
    /** A link or notification the app was opened with, handled once by the UI. */
    private val pending = MutableStateFlow<Intent?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) finishSplashWithWordmark()
        // Until the theme is known (light by default; AllodTheme switches the bars).
        val lightBars = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = lightBars, navigationBarStyle = lightBars)
        if (savedInstanceState == null) pending.value = intent
        // Endpoints can rotate: ask the distributor again on every start.
        Push.registerAll()
        // New app versions (NIP-82 releases), at most every 12 hours unless turned off.
        Wallets.scope.launch { net.allod.wallet.update.Updater.checkIfDue(applicationContext) }
        setContent {
            AllodTheme {
                // Status and navigation bar icons follow the theme.
                val dark = net.allod.wallet.ui.Appearance.isDark()
                LaunchedEffect(dark) {
                    val bars = if (dark) SystemBarStyle.dark(Color.TRANSPARENT) else SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                    enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
                }
                val nav = remember { Nav() }
                LaunchedEffect(Unit) {
                    pending.collect { intent ->
                        if (intent != null) {
                            handle(nav, intent)
                            pending.value = null
                        }
                    }
                }
                AppRoot(nav)
            }
        }
    }

    override fun onStart() {
        super.onStart()
        AppLock.onStart()
    }

    // Android lets an app read the clipboard only while its window has focus.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) net.allod.wallet.ui.SecretClip.onResume(this)
    }

    override fun onStop() {
        super.onStop()
        AppLock.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Two phones that both show a code to be paid: neither should turn into the payer.
        if (intent.action == NfcAdapter.ACTION_NDEF_DISCOVERED && TapTag.justShown()) return
        pending.value = intent
    }

    private fun handle(nav: Nav, intent: Intent) {
        intent.getStringExtra(NotifyChannel.EXTRA_WALLET)?.let { id ->
            if (Wallets.byId(id) != null) Wallets.setActive(id)
            nav.reset()
            return
        }
        val data = intent.dataString ?: return
        handleIncomingLink(nav, data, tapped = intent.action == NfcAdapter.ACTION_NDEF_DISCOVERED)
    }
}
