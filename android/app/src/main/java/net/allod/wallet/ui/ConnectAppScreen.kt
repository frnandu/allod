package net.allod.wallet.ui

import android.content.Intent
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.allod.wallet.NwcUri
import net.allod.wallet.WalletAuthRequest
import net.allod.wallet.WalletEntry
import net.allod.wallet.Wallets
import net.allod.wallet.formatSats
import rust.nostr.sdk.Keys

private const val DAY = 86_400L
private val BUDGETS = listOf(10_000L, 100_000L, 1_000_000L)
private val RENEWALS = listOf("daily" to "Daily", "weekly" to "Weekly", "monthly" to "Monthly", "yearly" to "Yearly", "never" to "Once")

/**
 * An app asks for a connection: to its own key (NWC-08 `nostr+walletauth://`) or to one Allod
 * makes and hands back (NWC-07 `nostrnwc://connect`). The user sees the app, the wallet the
 * connection is made in (one whose connection may `create_connection`), what it may do, and
 * picks its budget and expiry, then approves or declines.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ConnectAppScreen(nav: Nav, link: String) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val parsed = remember(link) { runCatching { WalletAuthRequest.parse(link) } }
    val wallets by Wallets.list.collectAsState()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var done by remember { mutableStateOf<String?>(null) }

    // Methods can change since the wallet was added: ask again.
    LaunchedEffect(Unit) { wallets.forEach { w -> launch { runCatching { Wallets.refreshInfo(w.id) } } } }

    AppScreen(
        "Connect app",
        onBack = null,
        leading = { IconButton(onClick = nav::back, enabled = !busy) { Icon(Icons.Default.Close, "Cancel") } },
    ) { padding ->
        val req = parsed.getOrElse {
            CenteredColumn(padding) {
                ErrorText("This connection request cannot be used: ${it.message}")
            }
            return@AppScreen
        }

        if (done != null) {
            CenteredColumn(padding) {
                AppIcon(req.icon, req.shownName, 72.dp)
                Spacer(Modifier.height(16.dp))
                Text("Connected", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(8.dp))
                Text(
                    "${req.shownName} can now use your wallet.",
                    textAlign = TextAlign.Center,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(24.dp))
                val back = done!!.takeIf { it.isNotEmpty() }
                if (back != null) {
                    GradientButton(onClick = { openLink(ctx, back) }, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Back to ${req.shownName}") }
                    Spacer(Modifier.height(8.dp))
                }
                GradientOutlinedButton(onClick = nav::reset, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Done") }
            }
            return@AppScreen
        }

        val able = wallets.filter { it.can("create_connection") }
        var walletId by remember { mutableStateOf<String?>(null) }
        val wallet = able.firstOrNull { it.id == walletId }
            ?: able.firstOrNull { it.id == Wallets.active?.id }
            ?: able.firstOrNull()
        var pickWallet by remember { mutableStateOf(false) }
        val optional = remember { mutableStateMapOf<String, Boolean>().apply { req.optionalMethods.forEach { put(it, true) } } }
        val methods = (req.requestMethods + req.optionalMethods.filter { optional[it] == true }).distinct()
        val spends = methods.any(WalletAuthRequest::spends)

        // Budget: an app's own limit can only be lowered (NWC-08: it must hold).
        val requestedSats = req.maxAmountMsat?.let { it / 1000 }
        val budgetOptions: List<Long?> = remember(req) {
            if (requestedSats != null) listOf(requestedSats) + BUDGETS.filter { it < requestedSats } else BUDGETS + null
        }
        var budget by remember { mutableStateOf<Long?>(requestedSats ?: 100_000L) }
        var renewal by remember { mutableStateOf(req.renewalPeriod ?: if (requestedSats != null) "never" else "monthly") }

        // Expiry: the app's own, or sooner; else the user's pick.
        val expiryOptions: List<Pair<String, Long?>> = remember(req) {
            val now = System.currentTimeMillis() / 1000
            val fixed = listOf("1 week" to now + 7 * DAY, "1 month" to now + 30 * DAY, "1 year" to now + 365 * DAY)
            val asked = req.expiresAt
            if (asked != null) listOf("Requested" to asked) + fixed.filter { it.second < asked } else fixed + ("Never" to null)
        }
        var expiry by remember { mutableStateOf(expiryOptions.first { it.first == "Requested" || it.first == "Never" }) }

        Column(Modifier.fillMaxSize().padding(padding)) {
            Column(
                Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Column(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    AppIcon(req.icon, req.shownName, 80.dp)
                    Spacer(Modifier.height(14.dp))
                    Text(req.shownName, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                    Text(
                        "wants to connect to your wallet",
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "The app chose this name and icon itself.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }

                if (wallet == null) {
                    ErrorText(
                        "None of your wallets can create connections for other apps. In Allod, give this phone's " +
                            "connection the \"Create connections\" permission (Connections → this connection → Permissions), " +
                            "or connect a wallet that offers create_connection.",
                    )
                } else if (able.size > 1) {
                    // Only a choice is worth showing: with one wallet there is nothing to pick.
                    Section("Wallet") {
                        SettingRow(
                            wallet.name,
                            walletSubtitle(wallet),
                            trailing = {
                                Icon(if (pickWallet) Icons.Default.KeyboardArrowUp else Icons.Default.KeyboardArrowDown, "Choose another wallet")
                            },
                            onClick = { pickWallet = !pickWallet },
                        )
                        if (pickWallet) {
                            able.filter { it.id != wallet.id }.forEach { w ->
                                SettingRow(
                                    w.name,
                                    walletSubtitle(w),
                                    divider = true,
                                    trailing = { RadioButton(selected = false, onClick = { walletId = w.id; pickWallet = false }) },
                                ) { walletId = w.id; pickWallet = false }
                            }
                        }
                    }
                }

                Section("Allow ${req.shownName} to") {
                    val shown = req.requestMethods.map(WalletAuthRequest::describe).distinct().ifEmpty { listOf(WalletAuthRequest.describe("get_info")) }
                    shown.forEachIndexed { i, d -> SettingRow(d, divider = i > 0, trailing = { Icon(Icons.Default.Check, null, tint = Positive) }) }
                    req.optionalMethods.forEach { m ->
                        val on = optional[m] == true
                        SettingRow(
                            WalletAuthRequest.describe(m),
                            "Optional",
                            divider = true,
                            trailing = { Switch(checked = on, onCheckedChange = { optional[m] = it }) },
                        ) { optional[m] = !on }
                    }
                    if (req.notificationTypes.isNotEmpty()) {
                        SettingRow("Get notified about payments", req.notificationTypes.joinToString(", "), divider = true, trailing = { Icon(Icons.Default.Check, null, tint = Positive) })
                    }
                    if (req.isolated) {
                        SettingRow("Use its own balance", "A sub-wallet that starts empty and sees only its own payments", divider = true, trailing = { Icon(Icons.Default.Check, null, tint = Positive) })
                    }
                }

                if (spends) {
                    Section("Budget") {
                        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                budgetOptions.forEach { b ->
                                    FilterChip(
                                        selected = budget == b,
                                        onClick = { budget = b },
                                        label = { Text(b?.let { compactSats(it) } ?: "Unlimited") },
                                    )
                                }
                            }
                            if (budget != null && requestedSats == null) {
                                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    RENEWALS.forEach { (key, label) ->
                                        FilterChip(selected = renewal == key, onClick = { renewal = key }, label = { Text(label) })
                                    }
                                }
                            }
                            Text(
                                budgetSummary(budget, renewal),
                                style = MaterialTheme.typography.bodyMedium,
                                color = if (budget == null) Danger else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }

                Section("Expires") {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            expiryOptions.forEach { o ->
                                FilterChip(selected = expiry == o, onClick = { expiry = o }, label = { Text(o.first) })
                            }
                        }
                        Text(
                            expiry.second?.let { "Stops working on ${fullTime(it)}" } ?: "Works until you revoke it",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }

                ErrorText(error)
                Spacer(Modifier.height(4.dp))
            }

            Column(Modifier.fillMaxWidth().padding(16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    redirectNote(req),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(bottom = 10.dp),
                )
                GradientButton(
                    enabled = !busy && wallet != null,
                    modifier = Modifier.fillMaxWidth().height(52.dp),
                    onClick = {
                        val w = wallet ?: return@GradientButton
                        busy = true
                        error = null
                        scope.launch {
                            try {
                                done = connect(req, w, methods.ifEmpty { listOf("get_info") }, if (spends) budget else null, renewal, expiry.second).orEmpty()
                                done?.takeIf { it.isNotEmpty() }?.let { openLink(ctx, it) }
                            } catch (e: Exception) {
                                error = e.message ?: e.javaClass.simpleName
                            }
                            busy = false
                        }
                    },
                ) {
                    if (busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = Color.White) else Text("Connect")
                }
            }
        }
    }
}

/**
 * Creates the connection in [w] and returns the link that takes the user back to the app
 * (null when there is none): NWC-08's `return_to` with the new connection's details, or
 * NWC-07's callback with the whole connection link.
 */
private suspend fun connect(
    req: WalletAuthRequest,
    w: WalletEntry,
    methods: List<String>,
    budgetSats: Long?,
    renewal: String,
    expiresAt: Long?,
): String? {
    val asked = req.copy(
        maxAmountMsat = budgetSats?.let { it * 1000 },
        renewalPeriod = if (budgetSats != null) renewal else null,
        expiresAt = expiresAt,
    )
    val keys = if (req.deepLink) Keys.generate() else null
    val pubkey = keys?.publicKey()?.toHex() ?: req.pubkey!!
    val client = Wallets.client(w.id) ?: throw IllegalStateException("wallet not found")
    val r = client.createConnection(asked, pubkey, methods)
    val walletPubkey = r.optString("wallet_pubkey").lowercase()
    Wallets.log("Connected ${req.shownName} to ${w.name}")
    val relays = r.optJSONArray("relays")?.let { a -> (0 until a.length()).map(a::optString).filter { it.isNotEmpty() } }
        ?.ifEmpty { null }
        ?: NwcUri.parse(w.uri).relays
    val lud16 = w.lud16.takeIf { !req.isolated }
    val returnTo = req.returnTo ?: return null
    if (keys != null) {
        require(walletPubkey.length == 64) { "the wallet did not return the new connection's key" }
        val nwc = WalletAuthRequest.connectionLink(walletPubkey, relays, keys.secretKey().toHex(), lud16)
        return WalletAuthRequest.callbackLink(returnTo, nwc)
    }
    if (walletPubkey.isEmpty()) return null
    return WalletAuthRequest.returnLink(returnTo, relays.first(), walletPubkey, req.state!!, lud16)
}

/** Where Connect takes the user: the app's link without its query (which may carry secrets). */
private fun redirectNote(req: WalletAuthRequest): String {
    val to = req.returnTo ?: return "After connecting you stay in Allod; return to the app yourself."
    val shown = to.substringBefore('#').substringBefore('?').let { if (it.length > 80) it.take(79) + "…" else it }
    return "After connecting, Allod opens $shown"
}

private fun walletSubtitle(w: WalletEntry) =
    listOfNotNull(w.lud16 ?: w.alias, w.connectionName?.takeIf { it != w.name && it != w.lud16 }).joinToString(" · ").ifEmpty { null }

private fun compactSats(sats: Long): String = when {
    sats >= 1_000_000 && sats % 1_000_000 == 0L -> "${sats / 1_000_000}M sats"
    sats >= 1_000 && sats % 1_000 == 0L -> "${sats / 1_000}k sats"
    else -> formatSats(sats)
}

private fun budgetSummary(budget: Long?, renewal: String): String {
    budget ?: return "No limit: the app can spend the wallet's whole balance"
    val period = when (renewal) {
        "daily" -> " per day"
        "weekly" -> " per week"
        "monthly" -> " per month"
        "yearly" -> " per year"
        else -> " in total"
    }
    return "Up to ${formatSats(budget)}$period"
}

/** The app's icon (https only), or its initial on the brand gradient while loading or without one. */
@Composable
private fun AppIcon(url: String?, name: String, size: Dp) {
    val bitmap by produceState<ImageBitmap?>(null, url) { value = url?.let { loadIcon(it) } }
    val shape = RoundedCornerShape(size / 4)
    val b = bitmap
    if (b != null) {
        Image(b, null, Modifier.size(size).clip(shape), contentScale = ContentScale.Crop)
    } else {
        Box(Modifier.size(size).clip(shape).background(brandGradient()), contentAlignment = Alignment.Center) {
            Text(
                name.firstOrNull { it.isLetterOrDigit() }?.uppercase() ?: "?",
                color = Color.White,
                fontSize = (size.value * 0.42f).sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

private suspend fun loadIcon(url: String): ImageBitmap? = withContext(Dispatchers.IO) {
    runCatching {
        val c = java.net.URL(url).openConnection() as java.net.HttpURLConnection
        c.connectTimeout = 5_000
        c.readTimeout = 5_000
        c.instanceFollowRedirects = true
        try {
            if (c.responseCode != 200 || (c.contentLengthLong > 1_000_000)) return@runCatching null
            val bytes = c.inputStream.use { s ->
                val out = java.io.ByteArrayOutputStream()
                val buf = ByteArray(16_384)
                while (out.size() <= 1_000_000) {
                    val n = s.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                }
                out.toByteArray()
            }
            if (bytes.size > 1_000_000) return@runCatching null
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
        } finally {
            c.disconnect()
        }
    }.getOrNull()
}

private fun openLink(ctx: android.content.Context, link: String) {
    runCatching {
        ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }.onFailure { Wallets.log("Cannot open the app's return link: ${it.message}") }
}
