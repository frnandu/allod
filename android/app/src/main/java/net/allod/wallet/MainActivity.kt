package net.allod.wallet

import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import androidx.fragment.app.FragmentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import net.allod.wallet.ui.AllodTheme
import net.allod.wallet.ui.AppNav
import net.allod.wallet.ui.LockScreen
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import net.allod.wallet.ui.Nav
import net.allod.wallet.ui.Route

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
                // Edge-to-edge (targetSdk 35): the background goes behind the system bars,
                // the content stays clear of them (and of the keyboard).
                val locked by AppLock.locked.collectAsState()
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    Box(Modifier.safeDrawingPadding()) { AppNav(nav) }
                    // Covers the app (and keeps its state) until the user unlocks.
                    if (locked) LockScreen()
                    // Once after an update: what's new, and a zap to the app.
                    val whatsNew by net.allod.wallet.update.Updater.whatsNew.collectAsState()
                    whatsNew?.let { info ->
                        if (!locked) net.allod.wallet.ui.WhatsNewSheet(nav, info) { net.allod.wallet.update.Updater.whatsNew.value = null }
                    }
                }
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
        pending.value = intent
    }

    private fun handle(nav: Nav, intent: Intent) {
        intent.getStringExtra(Notifier.EXTRA_WALLET)?.let { id ->
            if (Wallets.byId(id) != null) Wallets.setActive(id)
            nav.reset()
            return
        }
        val data = intent.dataString ?: return
        val scheme = data.substringBefore(':').lowercase()
        when {
            scheme.startsWith("nostr+walletconnect") || scheme == "nostrwalletconnect" -> nav.go(Route.AddWallet(data))
            Wallets.list.value.isEmpty() -> {}
            // An app asks for a connection of its own (NWC-08).
            WalletAuthRequest.isLink(data) -> {
                nav.reset()
                nav.go(Route.ConnectApp(data))
            }
            // lightning:, bitcoin:, lnurlp: — pay it.
            else -> {
                nav.reset()
                nav.go(Route.PayTo(data))
            }
        }
    }
}
