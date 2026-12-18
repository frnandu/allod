package net.allod.wallet.ui

import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.draw.clip
import androidx.compose.material3.rememberTooltipState
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipAnchorPosition
import androidx.compose.material3.RichTooltip
import androidx.compose.material.icons.outlined.Info
import androidx.compose.foundation.layout.Box
import net.allod.wallet.WalletAddress
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.material3.Surface
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.clickable
import net.allod.wallet.formatSats
import net.allod.wallet.NwcException
import kotlinx.coroutines.CancellationException
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.runtime.key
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import net.allod.wallet.WalletEntry
import net.allod.wallet.Wallets
import net.allod.wallet.checkMadeInvoice
import net.allod.wallet.checkMadeOffer

/** What Receive can show: one of the wallet's names, its BOLT12 offer, or a BOLT11 invoice. */
private sealed interface Code {
    data class Name(val address: String) : Code
    data object Offer : Code
    data object Invoice : Code
}

/** What a code was asked for (`sats` null: any amount), to never show it for anything else. */
private data class Asked(val code: Code, val sats: Long?, val description: String)

/** BOLT12 requires a description in an offer with an amount; payers see it. */
private const val DEFAULT_DESCRIPTION = "Payment"

/** Wallets that answered that they make no invoice without an amount: not asked again until the app restarts. */
private val needAmount = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

/**
 * Reusable codes (the wallet's names and its BOLT12 offer) or one for a single payment (a BOLT11
 * invoice), all with one amount field. Without an amount the code shows at once; an offer and an
 * invoice for an amount are made when asked. A name carries no amount, so entering one while a
 * name is chosen goes on with the offer.
 */
@Composable
fun ReceiveScreen(nav: Nav) {
    val wallets by Wallets.list.collectAsState()
    val activeId by Wallets.activeId.collectAsState()
    val wallet = wallets.firstOrNull { it.id == activeId } ?: wallets.firstOrNull() ?: return
    val names = wallet.receiveNames
    val canOffer = wallet.can("make_offer")
    val canInvoice = wallet.can("make_invoice")
    // The address first when the wallet has one: it is what people know.
    val reusable: List<Code> = names.map { Code.Name(it.address) } + listOfNotNull(Code.Offer.takeIf { canOffer })
    var chosen by remember { mutableStateOf(reusable.firstOrNull()) }
    val picked = chosen?.takeIf { it in reusable } ?: reusable.firstOrNull()
    var single by remember { mutableStateOf(reusable.isEmpty()) }
    var amount by remember { mutableStateOf<Long?>(null) }
    val code: Code = when {
        single || picked == null -> Code.Invoice
        amount == null || picked == Code.Offer -> picked
        canOffer -> Code.Offer
        else -> Code.Invoice
    }
    var description by remember { mutableStateOf("") }
    val made = remember { mutableStateMapOf<Asked, String>() }
    val asked = Asked(code, amount, if (amount == null) "" else description.trim())
    val raw = made[asked]
    var making by remember { mutableStateOf(false) }
    var makeError by remember { mutableStateOf<String?>(null) }
    var amountNeeded by remember { mutableStateOf(wallet.id in needAmount) }
    var choosing by remember { mutableStateOf(false) }
    // Counts up to start the amount field anew, empty.
    var cleared by remember { mutableStateOf(0) }
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current

    suspend fun make(a: Asked) {
        making = true
        makeError = null
        try {
            val client = Wallets.client(wallet.id)!!
            made[a] = if (a.code == Code.Offer) {
                val text = a.description.ifEmpty { DEFAULT_DESCRIPTION }
                client.makeOffer(a.sats, text).optString("offer").also { checkMadeOffer(wallet, it, a.sats, text) }
            } else {
                client.makeInvoice(a.sats, a.description).optString("invoice").also { checkMadeInvoice(wallet, it, a.sats, a.description) }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (a.sats == null) amountNeeded = true
            // Many wallets, Allod included, answer that an invoice needs an amount: nothing to
            // report, the amount field asks for it. Not being reached is another matter.
            if (a.sats == null && e is NwcException && !e.outcomeUnknown && e.code != "RELAY") needAmount += wallet.id
            else makeError = e.message
        } finally {
            making = false
        }
    }
    fun create() {
        if (making || (amount ?: 0) <= 0) return
        focus.clearFocus()
        scope.launch { make(asked) }
    }
    fun clearAmount() {
        if (amount == null) return
        amount = null
        cleared++
    }
    val openInvoice = canInvoice && code == Code.Invoice && amount == null && !amountNeeded
    LaunchedEffect(openInvoice, raw == null) { if (openInvoice && raw == null) make(asked) }

    // Payments that arrive while this screen is open (any of its codes).
    val openedAt = remember { System.currentTimeMillis() / 1000 - 5 }
    var received by remember { mutableStateOf<Long?>(null) }

    LaunchedEffect(wallet.id) {
        if (!wallet.can("list_transactions")) return@LaunchedEffect
        while (received == null) {
            val tx = runCatching {
                val page = Wallets.client(wallet.id)?.listTransactions(limit = 10, offset = 0, from = openedAt, type = "incoming")
                val list = page?.optJSONArray("transactions")
                (0 until (list?.length() ?: 0)).map { list!!.getJSONObject(it) }
                    .firstOrNull { it.optString("state").let { s -> s == "settled" || s.isEmpty() && it.optLong("settled_at") > 0 } }
            }.getOrNull()
            if (tx != null) {
                received = tx.optLong("amount") / 1000
                Wallets.paymentEvents.tryEmit(wallet.id)
                break
            }
            // Poll every 4 s, or at once when a push says something arrived.
            withTimeoutOrNull(4_000) { Wallets.paymentEvents.filter { it == wallet.id }.first() }
        }
    }

    AppScreen("Receive", onBack = nav::back) { padding ->
        if (received != null) {
            CenteredColumn(padding) {
                SuccessMark()
                Spacer(Modifier.height(24.dp))
                Text("Received", style = MaterialTheme.typography.headlineSmall)
                Spacer(Modifier.height(12.dp))
                AmountDisplay(received!!, big = false)
                Spacer(Modifier.height(32.dp))
                GradientButton(onClick = nav::home, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Done") }
            }
            return@AppScreen
        }
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (reusable.isEmpty() && !canInvoice) {
                ErrorText("This connection is not allowed to receive payments.")
                return@Column
            }
            if (reusable.isNotEmpty() && canInvoice) {
                MiniSwitch(listOf("Reusable", "Single use"), if (code == Code.Invoice) 1 else 0, enabled = true, Modifier.fillMaxWidth(), wide = true) { i ->
                    single = i == 1
                    makeError = null
                    if (!single) {
                        if (!canOffer) clearAmount()
                        // No keyboard over the code.
                        focus.clearFocus()
                    }
                }
            }
            if (canOffer || canInvoice) {
                key(cleared) {
                    AmountInput(null, { amount = it }, optional = !single || !amountNeeded, onDone = ::create)
                }
            }
            if (code == Code.Offer || code is Code.Name && reusable.size > 1) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (reusable.size > 1) {
                        Surface(
                            onClick = { choosing = true },
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.surfaceContainerHighest,
                            modifier = Modifier.weight(1f, fill = false),
                        ) {
                            Row(Modifier.padding(start = 14.dp, end = 8.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(codeIcon(code), null, Modifier.size(18.dp), tint = Teal)
                                Spacer(Modifier.width(8.dp))
                                Text(codeTitle(code, names), style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                                Icon(Icons.Default.KeyboardArrowDown, "Choose another code", Modifier.size(20.dp))
                            }
                        }
                    } else {
                        // Nothing to choose from, but what the code is should still be said.
                        Icon(codeIcon(code), null, Modifier.size(14.dp), tint = Teal)
                        Spacer(Modifier.width(6.dp))
                        Text(codeTitle(code, names), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (code == Code.Offer) Bolt12Info()
                }
            }
            // Whether a code is on screen to be paid: "Waiting for a payment" only then.
            var offerShown by remember { mutableStateOf(false) }
            var showing = raw != null
            when {
                code is Code.Name -> {
                    showing = true
                    NamePane(names.first { it.address == code.address })
                }
                code == Code.Offer && amount == null -> {
                    showing = offerShown
                    OfferPane(wallet) { offerShown = it }
                }
                raw != null && code == Code.Offer -> {
                    CodePane(raw, "BOLT12 offer", asked.description.ifEmpty { DEFAULT_DESCRIPTION } + "\nCan be paid any number of times.")
                    TextButton(onClick = { made.remove(asked) }) { Text("New offer") }
                }
                raw != null -> {
                    val use = if (amount == null) "Can be paid once, any amount." else "Can be paid once."
                    CodePane(raw, "Lightning invoice", listOfNotNull(asked.description.ifEmpty { null }, use).joinToString("\n"))
                    TextButton(onClick = { made.remove(asked) }) { Text("New invoice") }
                }
                openInvoice -> CircularProgressIndicator()
                else -> {
                    OutlinedTextField(description, { description = it.take(300) }, label = { Text("Description (optional)") }, modifier = Modifier.fillMaxWidth())
                    ErrorText(makeError)
                    GradientButton(
                        enabled = !making && (amount ?: 0) > 0,
                        onClick = ::create,
                        modifier = Modifier.fillMaxWidth().height(52.dp),
                    ) {
                        val what = if (code == Code.Offer) "offer" else "invoice"
                        Text(if (making) "Creating…" else "Create $what" + (amount?.takeIf { it > 0 }?.let { " for ${formatSats(it)}" } ?: ""))
                    }
                }
            }
            if (showing && wallet.can("list_transactions")) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(8.dp))
                    Text("Waiting for a payment", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
    if (choosing) {
        CodePicker(
            reusable,
            names,
            code,
            onPick = {
                chosen = it
                choosing = false
                makeError = null
                if (it is Code.Name) clearAmount()
            },
            onDismiss = { choosing = false },
        )
    }
}

private fun codeTitle(code: Code, names: List<WalletAddress>): String =
    if (code is Code.Name) names.first { it.address == code.address }.shown else "BOLT12 offer"

private fun codeIcon(code: Code) = if (code is Code.Name) Icons.Default.Person else AppIcons.Bolt

private val BOLT12_BENEFITS = listOf(
    "One code for many payments: print it or post it once",
    "For any amount, or a fixed one",
    "More private: it can hide which node is yours",
    "Works over Lightning itself, with no web server or domain",
)

/** A small "i" that explains, when tapped, what a BOLT12 offer is good for. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Bolt12Info() {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val state = rememberTooltipState(isPersistent = true)
    TooltipBox(
        positionProvider = TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Below),
        tooltip = {
            // The padding keeps it off the screen's edges.
            RichTooltip(Modifier.padding(horizontal = 16.dp), title = { Text("Why BOLT12?") }) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("Lightning's newer kind of payment code:")
                    for (benefit in BOLT12_BENEFITS) {
                        Row {
                            Text("•", Modifier.width(14.dp))
                            Text(benefit)
                        }
                    }
                    val link = TextLinkStyles(SpanStyle(color = Teal, textDecoration = TextDecoration.Underline))
                    Text(
                        buildAnnotatedString {
                            append("Learn more at ")
                            withLink(LinkAnnotation.Clickable("bolt12.org", link) { openUrl(ctx, "https://bolt12.org") }) { append("bolt12.org") }
                        },
                        Modifier.padding(top = 6.dp),
                    )
                }
            }
        },
        state = state,
        // Focusable: Back closes it, and screen readers reach the link.
        focusable = true,
        enableUserInput = false,
    ) {
        Box(
            Modifier.size(32.dp).clip(CircleShape).clickable(role = Role.Button) { scope.launch { state.show() } },
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Outlined.Info, "About BOLT12", Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Which reusable code to show: the wallet's names and its offer. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CodePicker(codes: List<Code>, names: List<WalletAddress>, selected: Code, onPick: (Code) -> Unit, onDismiss: () -> Unit) {
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            Text("Receive with", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp))
            for (c in codes) {
                Row(
                    Modifier.fillMaxWidth().clickable { onPick(c) }.padding(horizontal = 24.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(codeIcon(c), null, tint = Teal)
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(codeTitle(c, names), style = MaterialTheme.typography.bodyLarge)
                        Text(
                            when {
                                c !is Code.Name -> "Any amount, or the one you enter"
                                names.first { it.address == c.address }.lnurl -> "Lightning address, any amount"
                                else -> "BIP-353 name, any amount"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (c == selected) Icon(Icons.Default.Check, "Selected", tint = Teal)
                }
            }
        }
    }
}

@Composable
private fun CodePane(code: String, label: String, hint: String?) {
    val ctx = LocalContext.current
    QrCode(code)
    Text(
        code,
        style = MaterialTheme.typography.bodySmall.copy(fontFamily = if (code.contains('@')) AppFont else Mono),
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
        textAlign = TextAlign.Center,
        modifier = Modifier.padding(horizontal = 12.dp),
    )
    if (hint != null) Text(hint, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        GradientOutlinedButton(onClick = { copyText(ctx, label, code) }) {
            Icon(AppIcons.Copy, null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Copy")
        }
        GradientOutlinedButton(onClick = { shareText(ctx, code) }) {
            Icon(Icons.Default.Share, null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Share")
        }
    }
}

/** One of the wallet's names: its Lightning address, or a ₿name. */
@Composable
private fun NamePane(name: WalletAddress) {
    if (name.lnurl) {
        CodePane(name.address, "Lightning address", "Anyone can pay this address any amount, again and again.")
    } else {
        CodePane(name.shown, "BIP-353 name", "Paid to its BOLT12 offer: payers need a wallet that knows ₿names.")
    }
}

/** A reusable amountless BOLT12 offer, made once per wallet and kept. */
@Composable
private fun OfferPane(wallet: WalletEntry, onShown: (Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    suspend fun make() {
        busy = true
        error = null
        try {
            val offer = Wallets.client(wallet.id)!!.makeOffer(null, "").optString("offer")
            require(offer.isNotEmpty()) { "The wallet returned no offer" }
            checkMadeOffer(wallet, offer)
            Wallets.update(wallet.id) { it.copy(offer = offer) }
        } catch (e: Exception) {
            error = e.message
        }
        busy = false
    }
    // A kept offer is checked again (network, expiry): make a new one if it no longer fits.
    val keptOk = remember(wallet.offer, wallet.network) { wallet.offer?.let { runCatching { checkMadeOffer(wallet, it) }.isSuccess } ?: false }
    LaunchedEffect(wallet.id) { if (!keptOk) make() }
    val offer = wallet.offer?.takeIf { keptOk }
    LaunchedEffect(offer != null) { onShown(offer != null) }
    when {
        offer != null -> {
            CodePane(offer, "BOLT12 offer", "A reusable offer: it can be paid any amount, any number of times.")
            TextButton(enabled = !busy, onClick = { scope.launch { make() } }) { Text("New offer") }
        }
        busy -> CircularProgressIndicator()
    }
    ErrorText(error)
}
