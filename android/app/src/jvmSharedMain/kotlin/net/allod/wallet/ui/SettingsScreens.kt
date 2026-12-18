package net.allod.wallet.ui

import androidx.compose.ui.unit.sp
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import net.allod.wallet.LocalContext
import net.allod.wallet.Context
import org.jetbrains.compose.resources.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import net.allod.wallet.RelayState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import net.allod.wallet.CurrencySigns
import net.allod.wallet.Fiat
import net.allod.wallet.Push
import net.allod.wallet.resources.Res
import net.allod.wallet.resources.ic_launcher_foreground
import net.allod.wallet.SourceRate
import net.allod.wallet.Units
import net.allod.wallet.Wallets
import net.allod.wallet.formatSats
import net.allod.wallet.pay.Bip353Resolver

/** Settings: one row per section, each opening its own screen. */
@Composable
fun SettingsScreen(nav: Nav) {
    val ctx = LocalContext.current
    val wallets by Wallets.list.collectAsState()
    val currency by Fiat.currency.collectAsState()
    val bip177 by Units.bip177.collectAsState()

    AppScreen("Settings", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section {
                SettingRow(
                    "Wallets",
                    "${wallets.size} connected · using ${Wallets.active?.name.orEmpty()}",
                    AppIcons.Wallet,
                ) { nav.go(Route.WalletList) }
                SettingRow(
                    "Display",
                    listOf(
                        when (Appearance.mode.collectAsState().value) {
                            Appearance.Mode.SYSTEM -> "System theme"
                            Appearance.Mode.LIGHT -> "Light"
                            Appearance.Mode.DARK -> "Dark"
                        },
                        currency ?: "No fiat",
                        if (bip177) "₿" else "sats",
                    ).joinToString(" · "),
                    AppIcons.Money,
                    divider = true,
                ) { nav.go(Route.DisplaySettings) }
                if (net.allod.wallet.PushDistributors.supported) {
                    SettingRow("Notifications", pushSummary(ctx), Icons.Default.Notifications, divider = true) { nav.go(Route.Notifications) }
                }
                val lockOn by net.allod.wallet.AppLock.enabled.collectAsState()
                if (net.allod.wallet.platformKind == net.allod.wallet.PlatformKind.DESKTOP) {
                    SettingRow("Security", "Where the wallet keys are kept", Icons.Default.Lock, divider = true) { nav.go(Route.Security) }
                } else SettingRow("Security", if (lockOn) "Fingerprint or screen lock on" else "Fingerprint or screen lock off", Icons.Default.Lock, divider = true) { nav.go(Route.Security) }
                SettingRow("Payments", "BIP-353 names, DNSSEC", Icons.Default.Search, divider = true) { nav.go(Route.PaymentSettings) }
                val update by net.allod.wallet.update.Updater.state.collectAsState()
                SettingRow(
                    "About",
                    if (update is net.allod.wallet.update.Updater.State.Available) "Version ${net.allod.wallet.update.AppPackage.versionName} · update available" else "Version ${net.allod.wallet.update.AppPackage.versionName}",
                    Icons.Default.Info,
                    divider = true,
                ) { nav.go(Route.About) }
            }
            val donateHidden by net.allod.wallet.Donate.hidden.collectAsState()
            if (!donateHidden) DonateSection(nav)
        }
    }
}

/** Where donations go: resolved like anything typed on Send (BIP-353 first, then LNURL). */
/** Settings' donate box, until closed or after a donation (then About keeps a row). */
@Composable
private fun DonateSection(nav: Nav) {
    val ctx = LocalContext.current
    Section("Donate") {
        Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Row(verticalAlignment = Alignment.Top) {
                Text(
                    "Like using Allod? A few sats keep it free, open source and improving.",
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.weight(1f).padding(top = 12.dp),
                )
                IconButton(onClick = { net.allod.wallet.Donate.dismiss(ctx) }) {
                    Icon(Icons.Default.Close, "Hide (still in About)", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Box(Modifier.padding(end = 12.dp)) { DonateButtons(nav) }
        }
    }
}

/** ☕ 1k, 🍕 5k, 🚀 10k: each opens the confirm screen for Allod's address. */
@Composable
private fun DonateButtons(nav: Nav) {
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        for ((emoji, sats) in listOf("☕" to 1_000L, "🍕" to 5_000L, "🚀" to 10_000L)) {
            GradientOutlinedButton(
                onClick = { nav.go(Route.PayTo(net.allod.wallet.Donate.ADDRESS, sats)) },
                modifier = Modifier.weight(1f),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(vertical = 10.dp),
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(emoji, style = MaterialTheme.typography.headlineSmall)
                    Text("${sats / 1000}k", style = MaterialTheme.typography.titleSmall)
                }
            }
        }
    }
}

/**
 * Edits a wallet's Lightning address. It is checked before saving (it must answer LNURL-pay);
 * one that does not answer can still be saved on purpose. Empty removes it.
 */
@Composable
private fun AddressDialog(
    current: String?,
    walletNames: List<net.allod.wallet.WalletAddress>,
    onDismiss: () -> Unit,
    onFollow: (() -> Unit)?,
    onSave: (String?) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf(current.orEmpty()) }
    var checking by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    // Set after a failed check of exactly this text: the next Save keeps it anyway.
    var failedFor by remember { mutableStateOf<String?>(null) }
    val value = text.trim().lowercase()
    val name = net.allod.wallet.pay.HumanName.parse(value)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Lightning address") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    text,
                    { text = it.take(120); problem = null; failedFor = null },
                    singleLine = true,
                    placeholder = { Text("name@domain") },
                    isError = value.isNotEmpty() && name == null,
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = androidx.compose.ui.text.input.KeyboardType.Email),
                    modifier = Modifier.fillMaxWidth(),
                )
                // The wallet's own Lightning addresses: one tap, no check needed (the wallet says so).
                val choices = walletNames.filter { it.lnurl && it.address != value }
                if (choices.isNotEmpty()) {
                    Text("From the wallet", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    for (c in choices) {
                        Text(
                            c.address,
                            color = Teal,
                            modifier = Modifier.fillMaxWidth().clickable { onSave(c.address) }.padding(vertical = 6.dp),
                        )
                    }
                }
                if (onFollow != null) {
                    TextButton(onClick = onFollow, contentPadding = androidx.compose.foundation.layout.PaddingValues(0.dp)) {
                        Text("Follow the wallet's address again")
                    }
                }
                Text(
                    problem ?: "Shown on Receive and Home. Leave empty for none.",
                    style = MaterialTheme.typography.bodySmall,
                    color = if (problem != null) Danger else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = !checking && (value.isEmpty() || name != null),
                onClick = {
                    when {
                        value.isEmpty() -> onSave(null)
                        name!!.address == current || failedFor == value -> onSave(name.address)
                        else -> scope.launch {
                            checking = true
                            val ok = runCatching { net.allod.wallet.pay.Lnurl.fetchPay(net.allod.wallet.pay.Lnurl.addressUrl(name.user, name.domain), name.address) }
                            checking = false
                            if (ok.isSuccess) {
                                onSave(name.address)
                            } else {
                                problem = "$value does not answer: ${ok.exceptionOrNull()?.message ?: "no reply"}. Save again to keep it anyway."
                                failedFor = value
                            }
                        }
                    }
                },
            ) { Text(if (checking) "Checking…" else if (failedFor == value && value.isNotEmpty()) "Save anyway" else "Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** One wallet's notification state, for its row. */
private fun pushSummary(w: net.allod.wallet.WalletEntry, status: String?, on: Boolean): String = when {
    w.vapid == null -> "Not offered by this wallet"
    !on -> "Off for this wallet"
    status != null && status != "Off" -> status
    w.pushEndpoint != null -> "On"
    else -> "Waiting for the distributor"
}

private fun pushSummary(ctx: Context): String = when {
    !Push.enabled(ctx) -> "Off"
    Push.preferredDistributor(ctx) == null -> "Needs a UnifiedPush distributor"
    else -> "On via ${Push.distributorLabel(ctx, Push.preferredDistributor(ctx)!!)}"
}

@Composable
fun DisplaySettingsScreen(nav: Nav) {
    val ctx = LocalContext.current
    val currency by Fiat.currency.collectAsState()
    val bip177 by Units.bip177.collectAsState()
    val asCode by Fiat.asCode.collectAsState()
    val showBudget by Wallets.showBudget.collectAsState()

    AppScreen("Display", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section("Theme") {
                val theme by Appearance.mode.collectAsState()
                UnitRow("System default", if (net.allod.wallet.platformKind == net.allod.wallet.PlatformKind.DESKTOP) "Follows the system's dark theme setting" else "Follows Android's dark theme setting", selected = theme == Appearance.Mode.SYSTEM) { Appearance.set(ctx, Appearance.Mode.SYSTEM) }
                UnitRow("Light", "Always light", selected = theme == Appearance.Mode.LIGHT, divider = true) { Appearance.set(ctx, Appearance.Mode.LIGHT) }
                UnitRow("Dark", "Always dark", selected = theme == Appearance.Mode.DARK, divider = true) { Appearance.set(ctx, Appearance.Mode.DARK) }
            }
            Section("Bitcoin unit") {
                UnitRow("Sats", formatSats(21_000, bip177 = false), selected = !bip177) { Units.setBip177(ctx, false) }
                UnitRow("₿", formatSats(21_000, bip177 = true), selected = bip177, divider = true) { Units.setBip177(ctx, true) }
            }
            Section("Fiat") {
                val on = currency != null
                SettingRow(
                    "Show fiat amounts",
                    if (on) "Average of ${Fiat.sourceNames.joinToString()}" else "Amounts in ${Units.name(bip177)} only; no exchange rates are fetched",
                    trailing = { Switch(checked = on, onCheckedChange = { Fiat.setEnabled(ctx, it) }) },
                ) { Fiat.setEnabled(ctx, !on) }
                if (on) {
                    SettingRow("Currency", "${Fiat.flag(currency!!)} $currency · ${Fiat.displayName(currency!!)}", divider = true) { nav.go(Route.Currency) }
                    val sign = CurrencySigns.sign(currency!!)
                    SettingRow(
                        "Written as",
                        CurrencySigns.write(net.allod.wallet.Num.integer(100), currency!!, asCode),
                        divider = true,
                        trailing = {
                            SlidingChoice(listOf(sign, currency!!), listOf("Symbol, $sign", "Code, $currency"), if (asCode) 1 else 0) { Fiat.setAsCode(ctx, it == 1) }
                        },
                    ) { Fiat.setAsCode(ctx, !asCode) }
                    val details by Fiat.details.collectAsState()
                    val rate = Fiat.rates.collectAsState().value[currency]
                    LaunchedEffect(currency) { Fiat.ensureRate(ctx, currency!!) }
                    val answered = details[currency]?.sources?.count { it.rate != null }
                    SettingRow(
                        "Exchange rate",
                        rate?.let { r ->
                            "1 BTC = ${Fiat.format(r, currency!!, asCode)}" + (answered?.let { " · average of $it ${if (it == 1) "source" else "sources"}" } ?: "")
                        } ?: "Not fetched yet",
                        divider = true,
                    ) { nav.go(Route.Rates) }
                }
            }
            Section("Home") {
                SettingRow(
                    "Show budget",
                    "For connections with a spending limit",
                    trailing = { Switch(checked = showBudget, onCheckedChange = Wallets::setShowBudget) },
                ) { Wallets.setShowBudget(!showBudget) }
            }
        }
    }
}

@Composable
private fun UnitRow(title: String, example: String, selected: Boolean, divider: Boolean = false, onClick: () -> Unit) {
    SettingRow(
        title,
        example,
        divider = divider,
        trailing = { RadioButton(selected = selected, onClick = onClick) },
        onClick = onClick,
    )
}

@Composable
fun PaymentSettingsScreen(nav: Nav) {
    val ctx = LocalContext.current
    var dns by remember { mutableStateOf(Wallets.settings(ctx).getString("dns_server", null) ?: Bip353Resolver.DEFAULT_SERVER) }
    var dnsDialog by remember { mutableStateOf(false) }

    AppScreen("Payments", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section("BIP-353 names") {
                SettingRow("DNS server", dns) { dnsDialog = true }
            }
            Text(
                "Names like ₿alice@example.com are looked up in DNS. The answer is used only when its DNSSEC signatures check out on this phone from the internet's root keys, so the DNS server does not have to be trusted.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }

    if (dnsDialog) {
        var value by remember { mutableStateOf(dns) }
        AlertDialog(
            onDismissRequest = { dnsDialog = false },
            title = { Text("DNS server") },
            text = { OutlinedTextField(value, { value = it.trim() }, label = { Text("IP address[:port]") }, singleLine = true) },
            confirmButton = {
                TextButton(onClick = {
                    Wallets.settings(ctx).edit().apply {
                        if (value.isEmpty() || value == Bip353Resolver.DEFAULT_SERVER) remove("dns_server") else putString("dns_server", value)
                    }.apply()
                    dns = value.ifEmpty { Bip353Resolver.DEFAULT_SERVER }
                    dnsDialog = false
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { dnsDialog = false }) { Text("Cancel") } },
        )
    }
}

@Composable
fun AboutScreen(nav: Nav) {
    AppScreen("About", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section {
                SettingRow("Version", net.allod.wallet.update.AppPackage.versionName, Icons.Default.Info)
                if (net.allod.wallet.update.AppPackage.updatesSupported) {
                    val update by net.allod.wallet.update.Updater.state.collectAsState()
                    SettingRow("App updates", updateSummary(update), AppIcons.ArrowDown, divider = true) { nav.go(Route.Update) }
                }
                SettingRow("Activity log", "Connection and notification steps", Icons.AutoMirrored.Filled.List, divider = true) { nav.go(Route.Log) }
            }
            Section {
                var open by remember { mutableStateOf(false) }
                SettingRow("Support Allod", "Send a few sats to ${net.allod.wallet.Donate.ADDRESS}", Icons.Default.FavoriteBorder) { open = !open }
                if (open) Box(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp)) { DonateButtons(nav) }
            }
        }
    }
}

@Composable
fun WalletListScreen(nav: Nav) {
    val wallets by Wallets.list.collectAsState()
    val activeId by Wallets.activeId.collectAsState()
    val balances by Wallets.balances.collectAsState()
    AppScreen("Wallets", onBack = nav::back, actions = {
        IconButton(onClick = { nav.go(Route.AddWallet(null)) }) { Icon(Icons.Default.Add, "Connect a wallet") }
    }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp)) {
            Section {
                wallets.forEachIndexed { i, w ->
                    SettingRow(
                        w.name,
                        listOfNotNull(
                            w.lud16 ?: w.alias,
                            w.connectionName?.takeIf { it != w.name && it != w.lud16 },
                            "connects apps".takeIf { w.can("create_connection") },
                            w.network,
                            balances[w.id]?.let(::formatSats),
                        ).joinToString(" · "),
                        divider = i > 0,
                        onClick = { nav.go(Route.WalletDetail(w.id)) },
                        trailing = {
                            RadioButton(selected = w.id == (activeId ?: wallets.firstOrNull()?.id), onClick = { Wallets.setActive(w.id) })
                        },
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
            Section {
                SettingRow("Connect a wallet", null, Icons.Default.Add) { nav.go(Route.AddWallet(null)) }
            }
            Text(
                "The selected wallet is the one Home, Send and Receive use. Switch wallets from Home too.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(16.dp),
            )
        }
    }
}

@Composable
private fun RelayRow(url: String, state: RelayState, divider: Boolean) {
    val (label, color) = when (state) {
        RelayState.ONLINE -> "Online" to Positive
        RelayState.CONNECTING -> "Connecting" to Color(0xFFF57C00) // orange
        RelayState.OFFLINE -> "Offline" to Danger
    }
    if (divider) HorizontalDivider(Modifier.padding(start = 16.dp), color = MaterialTheme.colorScheme.outlineVariant)
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            url.removePrefix("wss://").removePrefix("ws://").trimEnd('/'),
            style = MaterialTheme.typography.bodyLarge,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Spacer(Modifier.width(12.dp))
        Box(Modifier.size(8.dp).background(color, CircleShape))
        Spacer(Modifier.width(6.dp))
        Text(label, style = MaterialTheme.typography.bodyMedium, color = color)
    }
}

@Composable
fun WalletDetailScreen(nav: Nav, id: String) {
    val scope = rememberCoroutineScope()
    val wallets by Wallets.list.collectAsState()
    val status by Wallets.pushStatus.collectAsState()
    val w = wallets.firstOrNull { it.id == id } ?: return
    var rename by remember { mutableStateOf(false) }
    var editAddress by remember { mutableStateOf(false) }
    var confirmRemove by remember { mutableStateOf(false) }
    var confirmExport by remember { mutableStateOf(false) }
    var showCan by rememberSaveable { mutableStateOf(false) }
    var exportNote by remember { mutableStateOf<String?>(null) }
    val ctx = LocalContext.current
    var relays by remember { mutableStateOf<List<Pair<String, RelayState>>?>(null) }
    LaunchedEffect(id) { Wallets.refreshInfo(id) }
    // Relay states, refreshed while this screen is open (connects the wallet if needed).
    LaunchedEffect(id) {
        launch { runCatching { Wallets.client(id) } }
        while (true) {
            Wallets.existingClient(id)?.let { c -> relays = runCatching { c.relayStatuses() }.getOrNull() ?: relays }
            delay(2_000)
        }
    }

    AppScreen(w.name, onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section {
                SettingRow("Name", w.name, onClick = { rename = true })
                SettingRow("Lightning address", w.lud16 ?: "None: tap to add", divider = true, onClick = { editAddress = true })
                w.connectionName?.let { DetailRow("Connection name in the wallet", it) }
                w.alias?.takeIf { it.isNotEmpty() }?.let { DetailRow("Node", it) }
                w.network?.let { DetailRow("Network", it) }
            }
            Section("What this connection can do") {
                val can = listOfNotNull(
                    "Send to invoices and addresses".takeIf { w.can("pay_invoice") },
                    "Pay BOLT12 offers".takeIf { w.offerMethod != null },
                    "Create invoices".takeIf { w.can("make_invoice") },
                    "Create BOLT12 offers".takeIf { w.can("make_offer") },
                    "List transactions".takeIf { w.can("list_transactions") },
                    "Hold invoices".takeIf { w.can("make_hold_invoice") },
                    "Sign messages with the node key".takeIf { w.can("sign_message") },
                    "Push notifications".takeIf { w.vapid != null },
                    "Connect other apps (create_connection)".takeIf { w.can("create_connection") },
                )
                if (can.isEmpty()) {
                    SettingRow("Nothing beyond reading the balance")
                } else {
                    // Folded by default: a count, and whether it may connect other apps.
                    SettingRow(
                        if (can.size == 1) "1 permission" else "${can.size} permissions",
                        if (showCan) null else listOfNotNull("Tap to show", "can connect other apps".takeIf { w.can("create_connection") }).joinToString(" · "),
                        trailing = {
                            Icon(
                                if (showCan) Icons.Default.KeyboardArrowUp else Icons.Default.KeyboardArrowDown,
                                if (showCan) "Hide permissions" else "Show permissions",
                            )
                        },
                    ) { showCan = !showCan }
                    if (showCan) {
                        can.forEach { c -> SettingRow(c, divider = true, trailing = { Icon(Icons.Default.Check, null, tint = Positive) }) }
                    }
                }
            }
            if (net.allod.wallet.PushDistributors.supported) Section("Push notifications") {
                val off by Push.walletsOff.collectAsState()
                val on = w.id !in off
                val appOn = Push.enabled(LocalContext.current)
                SettingRow(
                    "Notify me about this wallet",
                    when {
                        w.vapid == null -> "Not offered by this wallet"
                        !appOn -> "Notifications are off for the app (Settings → Notifications)"
                        else -> pushSummary(w, status[w.id], on)
                    },
                    Icons.Default.Notifications,
                    trailing = {
                        if (w.vapid != null) {
                            Switch(checked = on, enabled = appOn, onCheckedChange = { v -> scope.launch { Push.setWalletEnabled(w.id, v) } })
                        }
                    },
                )
            }
            Section("Relays") {
                val uri = remember(w.uri) { runCatching { net.allod.wallet.NwcUri.parse(w.uri) }.getOrNull() }
                val shown = relays ?: uri?.relays?.map { it to RelayState.CONNECTING }.orEmpty()
                shown.forEachIndexed { i, (url, state) -> RelayRow(url, state, divider = i > 0) }
                if (shown.any { it.second == RelayState.OFFLINE }) {
                    TextButton(
                        onClick = { scope.launch { runCatching { Wallets.existingClient(w.id)?.reconnect() } } },
                        modifier = Modifier.padding(start = 8.dp, bottom = 4.dp),
                    ) { Text("Reconnect") }
                }
            }
            Section("Connection") {
                runCatching { net.allod.wallet.NwcUri.parse(w.uri) }.getOrNull()?.let {
                    DetailRow("Wallet service", it.walletPubkey, copy = true, mono = true)
                }
                SettingRow(
                    "Export connection link",
                    "Copies the nostr+walletconnect link, with its secret, to the clipboard",
                    divider = true,
                ) { confirmExport = true }
            }
            exportNote?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 16.dp)) }
            GradientOutlinedButton(
                onClick = { confirmRemove = true },
                modifier = Modifier.fillMaxWidth(),
                contentColor = Danger,
            ) { Text("Remove wallet") }
        }
    }

    if (editAddress) {
        AddressDialog(
            w.lud16,
            w.addresses,
            onDismiss = { editAddress = false },
            onFollow = if (w.addressEdited && w.addresses.any { it.lnurl }) ({ Wallets.followWalletAddress(w.id); editAddress = false }) else null,
        ) { Wallets.setAddress(w.id, it); editAddress = false }
    }
    if (rename) {
        var name by remember { mutableStateOf(w.name) }
        AlertDialog(
            onDismissRequest = { rename = false },
            title = { Text("Wallet name") },
            text = { OutlinedTextField(name, { name = it.take(40) }, singleLine = true) },
            confirmButton = { TextButton(onClick = { Wallets.rename(w.id, name); rename = false }) { Text("Save") } },
            dismissButton = { TextButton(onClick = { rename = false }) { Text("Cancel") } },
        )
    }
    if (confirmExport) {
        AlertDialog(
            onDismissRequest = { confirmExport = false },
            title = { Text("Export ${w.name}'s connection?") },
            text = {
                Text(
                    "The link contains this connection's secret key. Anyone who has it can spend from the wallet " +
                        "up to the connection's budget, see its balance and history, and create invoices, from anywhere, " +
                        "until the connection is revoked in the wallet.\n\n" +
                        "It will be copied to the clipboard, where other apps and keyboards may read it. Paste it only " +
                        "into an app you trust; Allod clears it from the clipboard after a minute." +
                        if (net.allod.wallet.AppLock.enabled.value) "\n\nYou will be asked for your fingerprint or screen lock." else "",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmExport = false
                    scope.launch {
                        // Settings → Security on: the unlock comes first.
                        if (net.allod.wallet.AppLock.enabled.value &&
                            !net.allod.wallet.AppLock.authenticate(ctx, "Export wallet connection", w.name)
                        ) {
                            exportNote = "Not exported: the unlock was cancelled."
                            return@launch
                        }
                        SecretClip.copy(ctx, "Wallet connection", w.uri)
                        exportNote = "Connection link copied. Allod clears it from the clipboard after a minute, or when you come back if it is still there."
                        Wallets.log("Exported the connection link of ${w.name}")
                    }
                }) { Text("Copy link", color = Danger) }
            },
            dismissButton = { TextButton(onClick = { confirmExport = false }) { Text("Cancel") } },
        )
    }
    if (confirmRemove) {
        AlertDialog(
            onDismissRequest = { confirmRemove = false },
            title = { Text("Remove ${w.name}?") },
            text = { Text("This phone forgets the connection and stops its notifications. The funds stay in the wallet; revoke the connection in the wallet too if it should no longer work.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemove = false
                    scope.launch {
                        Wallets.remove(w.id)
                        if (Wallets.list.value.isEmpty()) nav.reset() else nav.back()
                    }
                }) { Text("Remove", color = Danger) }
            },
            dismissButton = { TextButton(onClick = { confirmRemove = false }) { Text("Cancel") } },
        )
    }
}

/** Connect a `nostr+walletconnect://` link; also the welcome screen when there is no wallet yet. */
@Composable
fun AddWalletScreen(nav: Nav, link: String?) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val first = Wallets.list.collectAsState().value.isEmpty()
    var uri by remember(link) { mutableStateOf(link.orEmpty()) }
    var name by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var scanning by remember { mutableStateOf(false) }
    var scanError by remember { mutableStateOf<String?>(null) }
    val askNotifications = rememberNotificationPermission()

    if (scanning) {
        fun found(text: String) {
            if (!text.trim().startsWith("nostr+walletconnect:", ignoreCase = true)) {
                scanError = "That is not a wallet connection code"
                return
            }
            uri = text.trim()
            error = null
            scanning = false
        }
        val picker = rememberQrPicker({ scanError = it }, ::found)
        BackHandler { scanning = false }
        ScanSurface(
            title = "Connect a wallet",
            hint = "Point at a connection QR code",
            cameraReason = "Allow the camera to scan a connection QR code, or use the buttons below.",
            active = true,
            askCamera = true,
            busy = null,
            error = scanError,
            onDismissError = { scanError = null },
            onBack = { scanning = false },
            onResult = ::found,
        ) {
            ScanAction("Import", AppIcons.Image, picker)
            ScanAction("Paste", AppIcons.Paste) {
                val clip = clipboardText(ctx)
                if (clip.isEmpty()) scanError = "The clipboard is empty" else found(clip)
            }
        }
        return
    }

    AppScreen(if (first) "" else "Connect a wallet", onBack = if (first) null else nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (first) {
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                    Image(painterResource(Res.drawable.ic_launcher_foreground), null, Modifier.size(120.dp))
                    Wordmark(size = 40.sp)
                    Spacer(Modifier.height(8.dp))
                    Text(
                        "Connect your wallet with Nostr Wallet Connect. In Allod: Connections → New connection, then scan its QR code or open its link on this phone.",
                        textAlign = TextAlign.Center,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                GradientOutlinedButton(onClick = { scanError = null; scanning = true }, modifier = Modifier.weight(1f)) {
                    Icon(AppIcons.QrScan, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Scan")
                }
                GradientOutlinedButton(onClick = { uri = clipboardText(ctx); error = null }, modifier = Modifier.weight(1f)) {
                    Icon(AppIcons.Paste, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Paste")
                }
            }
            OutlinedTextField(
                uri,
                { uri = it; error = null },
                label = { Text("nostr+walletconnect:// link") },
                modifier = Modifier.fillMaxWidth(),
                maxLines = 4,
                textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = Mono),
            )
            OutlinedTextField(name, { name = it.take(40) }, label = { Text("Name (optional)") }, singleLine = true, modifier = Modifier.fillMaxWidth())
            ErrorText(error)
            GradientButton(
                enabled = !busy && uri.isNotBlank(),
                onClick = {
                    askNotifications()
                    busy = true
                    error = null
                    scope.launch {
                        try {
                            Wallets.add(uri, name)
                            // The link holds the connection's secret: do not leave it on the clipboard.
                            if (clipboardText(ctx) == uri.trim()) clearClipboard(ctx)
                            nav.reset()
                        } catch (e: Exception) {
                            error = e.message ?: "Could not connect"
                        }
                        busy = false
                    }
                },
                modifier = Modifier.fillMaxWidth().height(52.dp),
            ) {
                if (busy) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(12.dp))
                    Text("Connecting…")
                } else {
                    Text("Connect")
                }
            }
        }
    }
}

@Composable
fun CurrencyScreen(nav: Nav) {
    val ctx = LocalContext.current
    val current by Fiat.currency.collectAsState()
    var query by remember { mutableStateOf("") }
    fun matches(code: String) = query.isBlank() || code.contains(query.trim(), true) || Fiat.displayName(code).contains(query.trim(), true) ||
        CurrencySigns.sign(code).equals(query.trim(), true)
    val popular = Fiat.POPULAR.filter(::matches)
    val others = Fiat.others().filter(::matches)

    AppScreen("Fiat currency", onBack = nav::back) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            OutlinedTextField(
                query,
                { query = it },
                placeholder = { Text("Search") },
                leadingIcon = { Icon(Icons.Default.Search, null) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            )
            val pick = { code: String ->
                Fiat.setCurrency(ctx, code)
                Wallets.scope.launch { Fiat.ensureRate(ctx, code) }
                nav.back()
            }
            LazyColumn(Modifier.fillMaxSize()) {
                if (popular.isNotEmpty()) {
                    item(key = "h-popular") { ListHeader("Popular") }
                    items(popular, key = { "p-$it" }) { code ->
                        CurrencyRow(code, current == code) { pick(code) }
                    }
                }
                if (others.isNotEmpty()) {
                    item(key = "h-all") { ListHeader("All currencies") }
                    items(others, key = { "a-$it" }) { code ->
                        CurrencyRow(code, current == code) { pick(code) }
                    }
                }
                if (popular.isEmpty() && others.isEmpty()) {
                    item { Text("No currency matches.", color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(20.dp)) }
                }
            }
        }
    }
}

/** What each rate source said for the chosen currency, and the average used. */
@Composable
fun RatesScreen(nav: Nav) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val currency by Fiat.currency.collectAsState()
    val details by Fiat.details.collectAsState()
    var busy by remember { mutableStateOf(false) }
    val code = currency
    AppScreen("Exchange rate", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (code == null) {
                Text("Fiat amounts are off.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                return@Column
            }
            LaunchedEffect(code) { Fiat.ensureRate(ctx, code) }
            val info = details[code]
            val valid = info?.sources?.mapNotNull { it.rate }.orEmpty()
            Section("Average used") {
                SettingRow(
                    if (valid.isEmpty()) "No rate" else "1 BTC = ${Fiat.format(info!!.average, code)}",
                    info?.let { "Average of ${valid.size} of ${it.sources.size} sources · ${relativeTime(it.fetchedAt / 1000).replaceFirstChar { c -> c.lowercase() }}" } ?: "Fetching…",
                )
            }
            Section("Sources") {
                val rows = info?.sources ?: Fiat.sourceNames.map { SourceRate(it, null, null) }
                rows.forEachIndexed { i, r ->
                    SettingRow(
                        r.source,
                        when {
                            r.rate != null -> "1 BTC = ${Fiat.format(r.rate, code)}" + if (valid.size > 1 && info != null) {
                                val diff = (r.rate - info.average) / info.average * 100
                                " (" + net.allod.wallet.Num.signed(diff) + "%)"
                            } else ""
                            r.error != null -> "No answer: ${r.error}"
                            else -> "…"
                        },
                        divider = i > 0,
                    )
                }
            }
            Text(
                "Every source is asked at once; the rates that come back are averaged and kept for five minutes. Only the currency is sent, nothing about your wallet.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
            GradientOutlinedButton(
                enabled = !busy,
                onClick = {
                    busy = true
                    scope.launch {
                        Fiat.ensureRate(ctx, code, force = true)
                        busy = false
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(if (busy) "Refreshing…" else "Refresh now") }
        }
    }
}

@Composable
private fun ListHeader(title: String) {
    Text(
        title.uppercase(),
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 6.dp),
    )
}

/** "PLN · Polish Zloty - zł" */
@Composable
private fun CurrencyRow(code: String, selected: Boolean, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(Fiat.flag(code), style = MaterialTheme.typography.headlineSmall, modifier = Modifier.width(44.dp))
        Text("$code · ${Fiat.displayName(code)} - ${CurrencySigns.sign(code)}", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        if (selected) Icon(Icons.Default.Check, "Selected", tint = Teal)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NotificationsScreen(nav: Nav) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val wallets by Wallets.list.collectAsState()
    val status by Wallets.pushStatus.collectAsState()
    var enabled by remember { mutableStateOf(Push.enabled(ctx)) }
    var distributors by remember { mutableStateOf(Push.distributors(ctx)) }
    var selected by remember { mutableStateOf(Push.preferredDistributor(ctx)) }
    var expanded by remember { mutableStateOf(false) }
    val askNotifications = rememberNotificationPermission()

    AppScreen("Push notifications", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section {
                SettingRow(
                    "Notify me about payments",
                    "Even when the app is closed",
                    Icons.Default.Notifications,
                    trailing = {
                        Switch(checked = enabled, onCheckedChange = { on ->
                            enabled = on
                            scope.launch {
                                if (on) {
                                    askNotifications()
                                    Push.preferredDistributor(ctx)?.let { Push.useDistributor(it) }
                                } else {
                                    Push.turnOff()
                                }
                            }
                        })
                    },
                )
            }
            if (enabled) {
                if (distributors.isEmpty()) {
                    Section("Distributor") {
                        Text(
                            "Notifications travel through a UnifiedPush distributor app. None is installed: install ntfy (or Sunup, or gCompat-UP for Google's push servers), then tap Check again.",
                            modifier = Modifier.padding(16.dp),
                        )
                        Row(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            GradientButton(onClick = { openStore(ctx, "io.heckel.ntfy") }) { Text("Install ntfy") }
                            GradientOutlinedButton(onClick = { openUrl(ctx, "https://unifiedpush.org/users/distributors/") }) { Text("Others") }
                        }
                        TextButton(onClick = {
                            distributors = Push.distributors(ctx)
                            Push.preferredDistributor(ctx)?.let { pkg ->
                                selected = pkg
                                scope.launch { Push.useDistributor(pkg) }
                            }
                        }, modifier = Modifier.padding(start = 8.dp, bottom = 8.dp)) { Text("Check again") }
                    }
                } else {
                    Section("Distributor") {
                        ExposedDropdownMenuBox(expanded, { expanded = it }, Modifier.padding(16.dp)) {
                            OutlinedTextField(
                                value = selected?.let { Push.distributorLabel(ctx, it) }.orEmpty(),
                                onValueChange = {},
                                readOnly = true,
                                trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded) },
                                modifier = Modifier.menuAnchor(MenuAnchorType.PrimaryNotEditable).fillMaxWidth(),
                            )
                            ExposedDropdownMenu(expanded, { expanded = false }) {
                                for (pkg in distributors) {
                                    DropdownMenuItem(text = { Text(Push.distributorLabel(ctx, pkg)) }, onClick = {
                                        expanded = false
                                        selected = pkg
                                        scope.launch { Push.useDistributor(pkg) }
                                    })
                                }
                            }
                        }
                    }
                }
                Section("Wallets") {
                    val off by Push.walletsOff.collectAsState()
                    wallets.forEachIndexed { i, w ->
                        SettingRow(
                            w.name,
                            pushSummary(w, status[w.id], w.id !in off),
                            divider = i > 0,
                            trailing = {
                                if (w.vapid != null) {
                                    Switch(checked = w.id !in off, onCheckedChange = { on -> scope.launch { Push.setWalletEnabled(w.id, on) } })
                                }
                            },
                        )
                    }
                }
            }
            Text(
                "Each wallet gets its own endpoint from the distributor and encrypts every notification to keys only this phone holds; the distributor only relays ciphertext.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
}

@Composable
fun LogScreen(nav: Nav) {
    val lines by Wallets.log.collectAsState()
    AppScreen("Activity log", onBack = nav::back) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding).padding(horizontal = 16.dp)) {
            if (lines.isEmpty()) item { Text("Nothing yet.", modifier = Modifier.padding(16.dp)) }
            items(lines) { Text(it, style = MaterialTheme.typography.bodySmall.copy(fontFamily = Mono), modifier = Modifier.padding(vertical = 4.dp)) }
        }
    }
}
