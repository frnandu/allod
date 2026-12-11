package net.allod.wallet.desktop

import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import java.awt.Dimension
import net.allod.wallet.DesktopContext
import net.allod.wallet.loadApp
import net.allod.wallet.resources.Res
import net.allod.wallet.resources.allod_icon
import net.allod.wallet.ui.AllodTheme
import net.allod.wallet.ui.AppRoot
import net.allod.wallet.ui.DesktopBack
import net.allod.wallet.ui.Nav
import net.allod.wallet.ui.SecretClip
import net.allod.wallet.ui.handleIncomingLink
import org.jetbrains.compose.resources.painterResource

/**
 * Allod for the desktop: the same app as on Android in a phone-sized window. A link given on
 * the command line (nostr+walletconnect:, lightning:, bitcoin:, ...) is opened like a link
 * Android hands the app.
 */
fun main(args: Array<String>) {
    loadApp(DesktopContext)
    val link = args.firstOrNull { ':' in it }
    application {
        val state = rememberWindowState(size = DpSize(440.dp, 860.dp))
        Window(
            onCloseRequest = ::exitApplication,
            state = state,
            title = "Allod",
            icon = painterResource(Res.drawable.allod_icon),
            onPreviewKeyEvent = { e ->
                // Escape goes back, like Android's back gesture.
                e.type == KeyEventType.KeyDown && e.key == Key.Escape && DesktopBack.back()
            },
        ) {
            LaunchedEffect(Unit) { window.minimumSize = Dimension(360, 560) }
            AllodTheme {
                val nav = remember { Nav() }
                LaunchedEffect(Unit) { if (link != null) handleIncomingLink(nav, link) }
                // A secret copied a minute ago is cleared once the window is back in front.
                val focused = LocalWindowInfo.current.isWindowFocused
                LaunchedEffect(focused) { if (focused) SecretClip.onResume(DesktopContext) }
                AppRoot(nav)
            }
        }
    }
}
