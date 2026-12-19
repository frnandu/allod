package net.allod.wallet.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import net.allod.wallet.AppLock
import net.allod.wallet.WalletAuthRequest
import net.allod.wallet.Wallets
import net.allod.wallet.update.Updater

/**
 * The app inside its theme, as Android's activity and the desktop window show it: the screens,
 * the lock screen over them while locked, and "what's new" once after an update.
 */
@Composable
fun AppRoot(nav: Nav) {
    // Edge-to-edge (Android): the background goes behind the system bars, the content stays
    // clear of them (and of the keyboard).
    val locked by AppLock.locked.collectAsState()
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Box(Modifier.safeDrawingPadding()) { AppNav(nav) }
        TapLight.Overlay()
        // Covers the app (and keeps its state) until the user unlocks.
        if (locked) LockScreen()
        // Once after an update: what's new, and a zap to the app.
        val whatsNew by Updater.whatsNew.collectAsState()
        whatsNew?.let { info ->
            if (!locked) WhatsNewSheet(nav, info) { Updater.whatsNew.value = null }
        }
    }
}

/**
 * A link the app was opened with: a wallet connection, an app asking for a connection
 * (NWC-08), or something to pay (lightning:, bitcoin:, lnurlp:). `tapped`: read over NFC.
 */
fun handleIncomingLink(nav: Nav, data: String, tapped: Boolean = false) {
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
            if (tapped) TapLight.flash()
            nav.reset()
            nav.go(Route.PayTo(data, tapped = tapped))
        }
    }
}
