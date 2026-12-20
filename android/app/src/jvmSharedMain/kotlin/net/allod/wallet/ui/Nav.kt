package net.allod.wallet.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import net.allod.wallet.Wallets
import net.allod.wallet.pay.PayTarget

sealed interface Route {
    data object Home : Route
    /** `amountSats`: a preset amount (donations), changeable on the confirm screen. */
    data class Send(val input: String?, val amountSats: Long? = null) : Route
    /** `tapped`: read from another phone (NFC), so the amount is shown going over to it. */
    data class Confirm(val target: PayTarget, val amountSats: Long? = null, val tapped: Boolean = false) : Route

    /** Something known to pay (a link, Donate): straight to the confirm screen, resolved there. */
    data class PayTo(val input: String, val amountSats: Long? = null, val tapped: Boolean = false) : Route

    /** `fiat`: the amount as it was written when confirmed, if in fiat. */
    data class Paid(val amountMsat: Long, val feesMsat: Long?, val recipient: String?, val tapped: Boolean = false, val fiat: String? = null) : Route
    data object Receive : Route
    data object Transactions : Route
    data class TxDetail(val json: String) : Route
    data object Settings : Route
    data object DisplaySettings : Route
    data object PaymentSettings : Route
    data object Security : Route
    data object About : Route
    data object Update : Route
    data object WalletList : Route
    data class WalletDetail(val id: String) : Route
    data class AddWallet(val link: String?) : Route
    /** An app's `nostr+walletauth://` request for a connection (NWC-08). */
    data class ConnectApp(val link: String) : Route
    data object Currency : Route
    data object Rates : Route
    data object Notifications : Route
    data object Log : Route
}

/** A plain back stack: Home (or the welcome screen without wallets) at the bottom. */
class Nav {
    val stack = mutableStateListOf<Route>(root())

    private fun root(): Route = if (Wallets.list.value.isEmpty()) Route.AddWallet(null) else Route.Home

    val current get() = stack.last()

    fun go(r: Route) {
        stack.add(r)
    }

    /** Replaces the current screen (no way back to it). */
    fun replace(r: Route) {
        stack[stack.lastIndex] = r
    }

    fun back() {
        if (stack.size > 1) stack.removeAt(stack.lastIndex)
    }

    fun home() = reset()

    /** Back to the root, e.g. after connecting the first wallet or removing the last. */
    fun reset() {
        stack.clear()
        stack.add(root())
    }
}

/** How long one screen takes to give way to the next: screens are changed all the time. */
internal const val SCREEN_FADE_IN_MS = 180
internal const val SCREEN_FADE_OUT_MS = 120

@Composable
fun AppNav(nav: Nav) {
    // Behind the lock screen Back is not for the screens: it leaves the app as it does anywhere.
    val locked by net.allod.wallet.AppLock.locked.collectAsState()
    BackHandler(enabled = nav.stack.size > 1 && !locked) { nav.back() }
    val saveable = rememberSaveableStateHolder()
    // The phones often still touch while a payment is confirmed: reading the same code again
    // must not start over.
    val paying = nav.current.let { it is Route.PayTo || it is Route.Confirm || it is Route.Paid }
    rememberTapToPay(active = paying, onError = {}, onResult = {})
    AnimatedContent(
        nav.current,
        transitionSpec = {
            // Home and Transactions sit side by side (swipe between them); the rest fade.
            when {
                initialState == Route.Home && targetState == Route.Transactions ->
                    slideInHorizontally { it } togetherWith slideOutHorizontally { -it / 3 } + fadeOut(tween(SCREEN_FADE_OUT_MS))
                initialState == Route.Transactions && targetState == Route.Home ->
                    slideInHorizontally { -it / 3 } + fadeIn(tween(SCREEN_FADE_IN_MS)) togetherWith slideOutHorizontally { it }
                // Both show the amount on its way to the other phone, at the same place.
                targetState.let { it is Route.Paid && it.tapped } -> EnterTransition.None togetherWith ExitTransition.None
                else -> fadeIn(tween(SCREEN_FADE_IN_MS)) togetherWith fadeOut(tween(SCREEN_FADE_OUT_MS))
            }
        },
        label = "screen",
    ) { route ->
        saveable.SaveableStateProvider(route.toString()) {
            when (route) {
                Route.Home -> HomeScreen(nav)
                is Route.Send -> SendScreen(nav, route.input, route.amountSats)
                is Route.Confirm -> ConfirmScreen(nav, route.target, route.amountSats, route.tapped)
                is Route.PayTo -> PayToScreen(nav, route.input, route.amountSats, route.tapped)
                is Route.Paid -> PaidScreen(nav, route.amountMsat, route.feesMsat, route.recipient, route.tapped, route.fiat)
                Route.Receive -> ReceiveScreen(nav)
                Route.Transactions -> TransactionsScreen(nav)
                is Route.TxDetail -> TxDetailScreen(nav, route.json)
                Route.Settings -> SettingsScreen(nav)
                Route.DisplaySettings -> DisplaySettingsScreen(nav)
                Route.PaymentSettings -> PaymentSettingsScreen(nav)
                Route.Security -> SecurityScreen(nav)
                Route.About -> AboutScreen(nav)
                Route.Update -> UpdateScreen(nav)
                Route.WalletList -> WalletListScreen(nav)
                is Route.WalletDetail -> WalletDetailScreen(nav, route.id)
                is Route.AddWallet -> AddWalletScreen(nav, route.link)
                is Route.ConnectApp -> ConnectAppScreen(nav, route.link)
                Route.Currency -> CurrencyScreen(nav)
                Route.Rates -> RatesScreen(nav)
                Route.Notifications -> NotificationsScreen(nav)
                Route.Log -> LogScreen(nav)
            }
        }
    }
}
