package net.allod.wallet.ui

import androidx.compose.material3.FilterChip
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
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

private enum class ReceiveKind(val label: String) { Offer("BOLT12 offer"), Invoice("Invoice"), Address("Address") }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReceiveScreen(nav: Nav) {
    val wallets by Wallets.list.collectAsState()
    val activeId by Wallets.activeId.collectAsState()
    val wallet = wallets.firstOrNull { it.id == activeId } ?: wallets.firstOrNull() ?: return
    val kinds = buildList {
        // The address first when the wallet has one: reusable, and what people know.
        if (wallet.receiveNames.isNotEmpty()) add(ReceiveKind.Address)
        if (wallet.can("make_offer")) add(ReceiveKind.Offer)
        if (wallet.can("make_invoice")) add(ReceiveKind.Invoice)
    }
    var kind by remember { mutableStateOf(kinds.firstOrNull()) }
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
            if (kinds.isEmpty()) {
                ErrorText("This connection is not allowed to receive payments.")
                return@Column
            }
            if (kinds.size > 1) {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    kinds.forEachIndexed { i, k ->
                        SegmentedButton(
                            selected = kind == k,
                            onClick = { kind = k },
                            shape = SegmentedButtonDefaults.itemShape(i, kinds.size),
                        ) { Text(k.label, maxLines = 1) }
                    }
                }
            }
            // Whether a code is on screen to be paid: "Waiting for a payment" only then.
            var showing by remember(kind) { mutableStateOf(kind == ReceiveKind.Address) }
            when (kind) {
                ReceiveKind.Offer -> OfferPane(wallet) { showing = it }
                ReceiveKind.Invoice -> InvoicePane(wallet) { showing = it }
                ReceiveKind.Address -> AddressPane(wallet)
                null -> {}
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

/** The wallet's names (its address first), with a picker when there are several. */
@Composable
private fun AddressPane(wallet: WalletEntry) {
    val names = wallet.receiveNames
    var picked by remember(wallet.id) { mutableStateOf(names.first().address) }
    val name = names.firstOrNull { it.address == picked } ?: names.first()
    if (names.size > 1) {
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            for (n in names) {
                FilterChip(selected = n.address == name.address, onClick = { picked = n.address }, label = { Text(n.shown, maxLines = 1) })
            }
        }
    }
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

@Composable
private fun InvoicePane(wallet: WalletEntry, onShown: (Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var amount by remember { mutableStateOf<Long?>(null) }
    var description by remember { mutableStateOf("") }
    var invoice by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val inv = invoice
    LaunchedEffect(inv != null) { onShown(inv != null) }
    if (inv != null) {
        amount?.let { AmountDisplay(it, big = false) }
        CodePane(inv, "Lightning invoice", description.ifBlank { null })
        TextButton(onClick = { invoice = null }) { Text("New invoice") }
        return
    }
    AmountInput(null, { amount = it })
    OutlinedTextField(description, { description = it.take(300) }, label = { Text("Description (optional)") }, modifier = Modifier.fillMaxWidth())
    ErrorText(error)
    GradientButton(
        enabled = !busy && (amount ?: 0) > 0,
        onClick = {
            busy = true
            error = null
            scope.launch {
                try {
                    val r = Wallets.client(wallet.id)!!.makeInvoice(amount, description.trim())
                    val raw = r.optString("invoice").ifEmpty { null } ?: error("The wallet returned no invoice")
                    checkMadeInvoice(wallet, raw, amount!!, description.trim())
                    invoice = raw
                } catch (e: Exception) {
                    error = e.message
                }
                busy = false
            }
        },
        modifier = Modifier.fillMaxWidth().height(52.dp),
    ) { Text(if (busy) "Creating…" else "Create invoice") }
}
