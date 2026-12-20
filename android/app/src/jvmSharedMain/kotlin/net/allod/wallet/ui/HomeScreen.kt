package net.allod.wallet.ui

import androidx.compose.foundation.clickable
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import net.allod.wallet.BalanceView
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import net.allod.wallet.LocalContext
import net.allod.wallet.Context
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import net.allod.wallet.Budget
import net.allod.wallet.Fiat
import net.allod.wallet.formatSats
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.ui.graphics.Color
import net.allod.wallet.Wallets

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(nav: Nav) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val wallets by Wallets.list.collectAsState()
    val activeId by Wallets.activeId.collectAsState()
    val balances by Wallets.balances.collectAsState()
    val budgets by Wallets.budgets.collectAsState()
    val showBudget by Wallets.showBudget.collectAsState()
    val active = wallets.firstOrNull { it.id == activeId } ?: wallets.firstOrNull() ?: return
    var refreshing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var switcher by remember { mutableStateOf(false) }
    val hiddenBalance = BalanceView.mode.collectAsState().value == BalanceView.Mode.HIDDEN

    suspend fun refresh() {
        error = try {
            Wallets.refreshBalance(active.id)
            null
        } catch (e: Exception) {
            e.message ?: "Could not reach the wallet"
        }
        // The budget is extra: a failure here does not hide the balance.
        if (error == null && Wallets.showBudget.value) runCatching { Wallets.refreshBudget(active.id) }
        Fiat.refresh(ctx)
    }

    LaunchedEffect(showBudget) { if (showBudget) runCatching { Wallets.refreshBudget(active.id) } }
    // Also runs again when the network comes back.
    val online = rememberOnline()
    LaunchedEffect(active.id, online) {
        refresh()
        Wallets.paymentEvents.collect { id -> if (id == active.id) refresh() }
    }

    AppScreen(
        title = active.name,
        onBack = null,
        leading = {
            Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                LogoTile(32.dp)
                // One wallet: no picker, the wordmark instead.
                if (wallets.size == 1) {
                    Spacer(Modifier.width(10.dp))
                    Wordmark()
                }
            }
        },
        titleContent = {
            if (wallets.size > 1) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier.clickable { switcher = true },
                ) {
                    Row(Modifier.padding(start = 14.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(AppIcons.Wallet, null, Modifier.size(18.dp), tint = Teal)
                        Spacer(Modifier.width(8.dp))
                        Text(active.name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        Icon(Icons.Default.KeyboardArrowDown, "Switch wallet", Modifier.size(20.dp))
                    }
                }
            }
        },
        actions = {
            OfflineIndicator(active.id)
            IconButton(onClick = { nav.go(Route.Transactions) }) { Icon(AppIcons.History, "Transactions") }
            IconButton(onClick = { nav.go(Route.Settings) }) { Icon(Icons.Default.Settings, "Settings") }
        },
    ) { padding ->
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = {
                scope.launch {
                    refreshing = true
                    refresh()
                    refreshing = false
                }
            },
            modifier = Modifier.fillMaxSize().padding(padding).swipe(onLeft = { nav.go(Route.Transactions) }),
        ) {
            Column(Modifier.fillMaxSize()) {
                UpdateBanner(nav)
                // Centered in the space between the top bar and the buttons; scrolls (and so
                // pulls to refresh) when the budget card makes it taller than that.
                androidx.compose.foundation.layout.BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .verticalScroll(rememberScrollState())
                            .heightIn(min = maxHeight)
                            .padding(horizontal = 24.dp, vertical = 24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        val balance = balances[active.id]
                        androidx.compose.foundation.layout.Box(Modifier.sunrise(active.id), contentAlignment = Alignment.Center) {
                            if (balance != null) {
                                BalanceDisplay(balance)
                            } else {
                                Text("…", style = MaterialTheme.typography.displayMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        val budget = budgets[active.id]
                        if (showBudget && budget != null) {
                            Spacer(Modifier.height(28.dp))
                            BudgetCard(budget)
                        }
                        if (error != null && balance == null) {
                            Spacer(Modifier.height(16.dp))
                            ErrorText(error)
                        }
                        active.lud16?.let {
                            Spacer(Modifier.height(12.dp))
                            Text(it, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                Row(
                    Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 20.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    // Little padding inside: with large text both words must still fit side by side.
                    val inside = androidx.compose.foundation.layout.PaddingValues(horizontal = 12.dp)
                    FilledTonalButton(
                        onClick = { nav.go(Route.Receive) },
                        modifier = Modifier.weight(1f).height(64.dp),
                        shape = RoundedCornerShape(20.dp),
                        contentPadding = inside,
                    ) {
                        Icon(AppIcons.ArrowDown, null)
                        Spacer(Modifier.width(8.dp))
                        Text("Receive", style = MaterialTheme.typography.titleMedium, maxLines = 1)
                    }
                    GradientButton(
                        onClick = { nav.go(Route.Send(null)) },
                        modifier = Modifier.weight(1f).height(64.dp),
                        shape = RoundedCornerShape(20.dp),
                        contentPadding = inside,
                    ) {
                        Icon(AppIcons.ArrowUp, null)
                        Spacer(Modifier.width(8.dp))
                        Text("Send", style = MaterialTheme.typography.titleMedium, maxLines = 1)
                    }
                }
            }
        }
    }

    if (switcher) {
        AppBottomSheet(onDismissRequest = { switcher = false }) {
            Column(Modifier.padding(bottom = 24.dp)) {
                Text("Wallets", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp))
                for (w in wallets) {
                    Row(
                        Modifier.fillMaxWidth().clickable {
                            Wallets.setActive(w.id)
                            switcher = false
                        }.padding(horizontal = 24.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(AppIcons.Wallet, null, tint = Teal)
                        Spacer(Modifier.width(16.dp))
                        Column(Modifier.weight(1f)) {
                            Text(w.name, style = MaterialTheme.typography.bodyLarge)
                            val sub = listOfNotNull(balances[w.id]?.let { if (hiddenBalance) BalanceView.MASK else net.allod.wallet.formatSats(it) }, w.lud16).joinToString(" · ")
                            if (sub.isNotEmpty()) Text(sub, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        if (w.id == active.id) Icon(Icons.Default.Check, "Active", tint = Teal)
                    }
                }
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                    TextButton(onClick = {
                        switcher = false
                        nav.go(Route.AddWallet(null))
                    }) {
                        Icon(Icons.Default.Add, null)
                        Spacer(Modifier.width(6.dp))
                        Text("Connect a wallet")
                    }
                    TextButton(onClick = {
                        switcher = false
                        nav.go(Route.WalletList)
                    }) { Text("Manage") }
                }
            }
        }
    }
}

/**
 * The balance, by [BalanceView]: sats big with fiat under it, fiat big with sats under it, or
 * hidden. Tapping it switches to the next view.
 */
@Composable
private fun BalanceDisplay(sats: Long) {
    val ctx = net.allod.wallet.LocalContext.current
    val mode by BalanceView.mode.collectAsState()
    val currency by net.allod.wallet.Fiat.currency.collectAsState()
    val rates by net.allod.wallet.Fiat.rates.collectAsState()
    val asCode by net.allod.wallet.Fiat.asCode.collectAsState()
    val fiat = remember(sats, currency, rates, asCode) { net.allod.wallet.Fiat.formatSats(sats) }
    Box(
        Modifier
            .clip(RoundedCornerShape(16.dp))
            .clickable(onClickLabel = "Switch the balance view") { BalanceView.next(ctx) }
            .padding(horizontal = 16.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        when {
            mode == BalanceView.Mode.HIDDEN -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(BalanceView.MASK, style = heroStyle(4), fontWeight = FontWeight.ExtraBold, maxLines = 1)
                Text("Tap to show", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            // Fiat view without a currency (turned off since): sats instead.
            mode == BalanceView.Mode.FIAT && currency != null -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                val shown = fiat ?: "…"
                FitToWidth(heroStyle(shown.length).copy(fontWeight = FontWeight.ExtraBold), shown) { style -> Text(shown, style = style, maxLines = 1, softWrap = false) }
                Text(net.allod.wallet.formatSats(sats), style = heroSecondStyle(), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            else -> AmountDisplay(sats, hero = true)
        }
    }
}

/** "12,000 sats left", what is used of the total and when it renews, with a bar. */
@Composable
private fun BudgetCard(b: Budget) {
    val hidden = BalanceView.mode.collectAsState().value == BalanceView.Mode.HIDDEN
    fun amount(sats: Long) = if (hidden) BalanceView.MASK else formatSats(sats)
    Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainer, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.Bottom) {
                Text("Budget", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                Text(
                    "${amount(b.leftSats)} left",
                    style = MaterialTheme.typography.titleSmall,
                    color = if (b.leftSats == 0L) Danger else MaterialTheme.colorScheme.onSurface,
                )
            }
            val used = if (b.totalMsat > 0) (b.usedMsat.toFloat() / b.totalMsat).coerceIn(0f, 1f) else 1f
            // Hidden: the bar's share of the budget is shown, not any amount.
            LinearProgressIndicator(
                progress = { used },
                modifier = Modifier.fillMaxWidth().height(6.dp),
                color = if (used >= 0.9f) Danger else Teal,
                trackColor = MaterialTheme.colorScheme.surfaceVariant,
                drawStopIndicator = {},
            )
            Text(
                if (hidden) "Used ${BalanceView.MASK} · ${renewalText(b)}" else "${formatSats(b.usedSats)} of ${formatSats(b.totalSats)} used · ${renewalText(b)}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private fun renewalText(b: Budget): String {
    val period = when (b.period) {
        "daily" -> "daily"
        "weekly" -> "weekly"
        "monthly" -> "monthly"
        "yearly" -> "yearly"
        else -> return "does not renew"
    }
    val at = b.renewsAt ?: return "renews $period"
    val d = at - System.currentTimeMillis() / 1000
    val whenText = when {
        d <= 0 -> "now"
        d < 3600 -> "in ${(d + 59) / 60} min"
        d < 48 * 3600 -> "in ${(d + 3599) / 3600} h"
        d < 14 * 86_400 -> "in ${(d + 86_399) / 86_400} days"
        else -> "on " + java.text.DateFormat.getDateInstance(java.text.DateFormat.MEDIUM).format(java.util.Date(at * 1000))
    }
    return "renews $period, next $whenText"
}
