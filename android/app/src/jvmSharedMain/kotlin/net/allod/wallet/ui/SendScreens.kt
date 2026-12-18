package net.allod.wallet.ui

import androidx.compose.ui.focus.focusRequester
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.IconButton
import androidx.compose.foundation.layout.imePadding
import androidx.compose.animation.core.animateFloat
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.Color
import net.allod.wallet.LocalContext
import net.allod.wallet.Context
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import net.allod.wallet.AppLock
import net.allod.wallet.Fiat
import net.allod.wallet.Units
import net.allod.wallet.PaymentLookup
import net.allod.wallet.PaymentOutcomeUnknown
import net.allod.wallet.Wallets
import net.allod.wallet.findPayment
import net.allod.wallet.pay.normalizeNetwork
import androidx.compose.material3.Checkbox
import androidx.compose.material3.TextButton
import kotlinx.coroutines.delay
import androidx.compose.foundation.clickable
import androidx.compose.ui.draw.clip
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import net.allod.wallet.formatSats
import net.allod.wallet.pay.Bip353Exception
import net.allod.wallet.pay.HumanName
import net.allod.wallet.pay.PayTarget
import net.allod.wallet.payMethod
import net.allod.wallet.payTarget

/**
 * Step 1: what to pay. Opens on the camera (portrait) with three ways around it: import a QR
 * code from a picture, type it, or paste it. Resolves it and moves on to [ConfirmScreen].
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun SendScreen(nav: Nav, initial: String?, presetSats: Long? = null) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var typing by remember { mutableStateOf(false) }
    // A code that just failed is not tried again while it stays in view.
    var lastFailed by remember { mutableStateOf<Pair<String, Long>?>(null) }

    fun resolve(text: String) {
        val s = text.trim()
        if (s.isEmpty() || busy != null) return
        // A connection request from an app (NWC-08 QR code or link), not a payment.
        if (net.allod.wallet.WalletAuthRequest.isLink(s)) {
            nav.replace(Route.ConnectApp(s))
            return
        }
        error = null
        busy = if (HumanName.parse(s.removePrefix("lightning:")) != null) "Looking up ${s.removePrefix("₿")} and checking DNSSEC…" else "Reading…"
        scope.launch {
            try {
                val target = Wallets.resolver().resolve(s)
                nav.replace(Route.Confirm(target, presetSats))
            } catch (e: Exception) {
                error = e.message ?: e.javaClass.simpleName
                lastFailed = s to System.currentTimeMillis()
            }
            busy = null
        }
    }

    fun scanned(text: String) {
        // This screen fades out with the camera still on: a code read by then is too late.
        if (nav.current !is Route.Send) return
        val failed = lastFailed
        if (failed != null && failed.first == text.trim() && System.currentTimeMillis() - failed.second < 4000) return
        resolve(text)
    }

    val picker = rememberQrPicker({ error = it }, ::resolve)

    ScanSurface(
        title = "Send",
        hint = "Point at an invoice, offer or address",
        cameraReason = "Allow the camera to scan invoices, offers and addresses, or use the buttons below.",
        active = busy == null && !typing,
        // A link opened from elsewhere goes straight on: no camera prompt for it.
        askCamera = initial.isNullOrBlank(),
        busy = busy,
        error = error,
        onDismissError = { error = null },
        onBack = nav::back,
        onResult = ::scanned,
    ) {
        ScanAction("Import", AppIcons.Image, picker)
        ScanAction("Type", AppIcons.Keyboard) { typing = true }
        ScanAction("Paste", AppIcons.Paste) {
            val clip = clipboardText(ctx)
            if (clip.isEmpty()) error = "The clipboard is empty" else resolve(clip)
        }
    }
    LaunchedEffect(Unit) { if (!initial.isNullOrBlank()) resolve(initial) }

    if (typing) {
        var text by remember { mutableStateOf("") }
        val focus = remember { androidx.compose.ui.focus.FocusRequester() }
        androidx.compose.material3.ModalBottomSheet(onDismissRequest = { typing = false }) {
            Column(
                Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(bottom = 24.dp).imePadding(),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text("Pay to", style = MaterialTheme.typography.titleLarge)
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text("Invoice, offer, address or bitcoin: link") },
                    placeholder = { Text("lno1…, lnbc1…, name@domain") },
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                    maxLines = 4,
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(
                        keyboardType = androidx.compose.ui.text.input.KeyboardType.Email,
                        imeAction = androidx.compose.ui.text.input.ImeAction.Go,
                    ),
                    keyboardActions = androidx.compose.foundation.text.KeyboardActions(onGo = {
                        typing = false
                        resolve(text)
                    }),
                )
                Text(
                    "BOLT11 invoices, BOLT12 offers, Lightning addresses, ₿name@domain (checked with DNSSEC) and bitcoin: links.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                GradientButton(
                    onClick = {
                        typing = false
                        resolve(text)
                    },
                    enabled = text.isNotBlank(),
                    modifier = Modifier.fillMaxWidth().height(52.dp),
                ) { Text("Continue") }
            }
            LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
        }
    }
}

/**
 * The confirm screen for something already known (a payment link, Donate): shown at once with
 * placeholders while the address, offer or LNURL is looked up, then the real [ConfirmScreen].
 */
@Composable
fun PayToScreen(nav: Nav, input: String, presetSats: Long? = null) {
    var target by remember { mutableStateOf<PayTarget?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableStateOf(0) }
    LaunchedEffect(attempt) {
        error = null
        try {
            target = Wallets.resolver().resolve(input.trim())
        } catch (e: Exception) {
            error = e.message ?: e.javaClass.simpleName
        }
    }
    target?.let {
        ConfirmScreen(nav, it, presetSats)
        return
    }

    val shown = input.trim().removePrefix("lightning:").removePrefix("LIGHTNING:")
    val name = HumanName.parse(shown)
    AppScreen("Confirm payment", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Box(Modifier.fillMaxWidth().padding(vertical = 16.dp), contentAlignment = Alignment.Center) {
                if (presetSats != null) AmountDisplay(presetSats) else Placeholder(Modifier.width(200.dp).height(52.dp))
            }
            Section {
                DetailRow("To", if (shown.length > 40) shown.take(20) + "…" + shown.takeLast(12) else shown)
                PlaceholderRow("Type")
                PlaceholderRow("Description")
            }
            if (error != null) {
                ErrorText(error)
                GradientOutlinedButton(onClick = { attempt++ }, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Try again") }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(10.dp))
                    Text(
                        if (name != null) "Looking up ${shown.removePrefix("₿")} and checking DNSSEC…" else "Getting payment details…",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            GradientButton(onClick = {}, enabled = false, modifier = Modifier.fillMaxWidth().height(56.dp)) {
                Text(presetSats?.let { "Pay ${formatSats(it)}" } ?: "Pay")
            }
        }
    }
}

/** A detail row whose value is still loading. */
@Composable
private fun PlaceholderRow(label: String) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp)) {
        Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(6.dp))
        Placeholder(Modifier.fillMaxWidth(0.6f).height(18.dp))
    }
}

/** A softly pulsing grey bar standing in for text that is on its way. */
@Composable
private fun Placeholder(modifier: Modifier) {
    val pulse = androidx.compose.animation.core.rememberInfiniteTransition(label = "placeholder")
    val alpha by pulse.animateFloat(
        initialValue = 0.35f,
        targetValue = 0.8f,
        animationSpec = androidx.compose.animation.core.infiniteRepeatable(
            androidx.compose.animation.core.tween(800),
            androidx.compose.animation.core.RepeatMode.Reverse,
        ),
        label = "alpha",
    )
    Box(modifier.background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = alpha), RoundedCornerShape(8.dp)))
}

private fun kindLabel(t: PayTarget) = when (t) {
    is PayTarget.Invoice -> "Lightning invoice"
    is PayTarget.Offer -> "BOLT12 offer"
    is PayTarget.LnurlTarget -> "BOLT11 invoice"
}

/**
 * Step 2: what is paid, to whom, how much; pays on confirmation. A Lightning address with a
 * BIP-353 record (`resolved`) may answer LNURL too: once it does, the Type row lets one switch.
 */
@Composable
fun ConfirmScreen(nav: Nav, resolved: PayTarget, presetSats: Long? = null) {
    val scope = rememberCoroutineScope()
    val wallets by Wallets.list.collectAsState()
    val activeId by Wallets.activeId.collectAsState()
    val balances by Wallets.balances.collectAsState()
    // The wallet that pays: the active one unless changed here (for this payment only).
    var chosenId by remember { mutableStateOf(activeId) }
    val wallet = wallets.firstOrNull { it.id == chosenId } ?: wallets.firstOrNull { it.id == activeId } ?: wallets.firstOrNull() ?: return
    var picking by remember { mutableStateOf(false) }
    val budgets by Wallets.budgets.collectAsState()
    LaunchedEffect(wallet.id) {
        runCatching { Wallets.refreshBalance(wallet.id) }
        runCatching { Wallets.refreshBudget(wallet.id) }
    }
    var lnurl by remember(resolved) { mutableStateOf<PayTarget.LnurlTarget?>(null) }
    LaunchedEffect(resolved) { lnurl = Wallets.resolver().lnurlOf(resolved) }
    // Null until switched by hand: BIP-353, unless this wallet can only pay the LNURL side.
    var viaLnurl by remember { mutableStateOf<Boolean?>(null) }
    val target = lnurl?.takeIf { viaLnurl ?: (payMethod(wallet, resolved).isFailure && payMethod(wallet, it).isSuccess) } ?: resolved
    val fixed = target.fixedAmountMsat?.let { it / 1000 }
    val initial = fixed ?: presetSats ?: (target as? PayTarget.Offer)?.uriAmountMsat?.let { it / 1000 }
    var amount by remember { mutableStateOf(initial) }
    var note by remember { mutableStateOf("") }
    var paying by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Set when the wallet did not answer in time: Pay stays locked while we look the payment up.
    var unknown by remember { mutableStateOf<PaymentLookup?>(null) }
    var unknownNote by remember { mutableStateOf("") }
    var fiatAck by remember { mutableStateOf(false) }
    val method = payMethod(wallet, target)
    val ctx = LocalContext.current
    val rates by Fiat.rates.collectAsState()
    val fiatOffer = (target as? PayTarget.Offer)?.offer?.takeIf { it.currency != null }
    if (fiatOffer != null) LaunchedEffect(Unit) { Fiat.ensureRate(ctx, fiatOffer.currency!!) }
    val fiatEstimate = remember(rates, fiatOffer) {
        fiatOffer?.let { o -> Fiat.minorToSats(o.currencyAmount ?: 0, o.currency!!) }
    }

    LaunchedEffect(unknown) {
        val lookup = unknown ?: return@LaunchedEffect
        unknownNote = "Checking the wallet's transactions…"
        // Look for it for about five minutes.
        repeat(60) {
            val tx = runCatching { findPayment(wallet, lookup) }.getOrNull()
            when (tx?.optString("state")) {
                "settled" -> {
                    Wallets.paymentEvents.tryEmit(wallet.id)
                    nav.replace(Route.Paid(tx.optLong("amount"), tx.optLong("fees_paid").takeIf { tx.has("fees_paid") }, target.recipient))
                    return@LaunchedEffect
                }
                "failed" -> {
                    unknown = null
                    error = "The payment failed" + (tx.optString("failure_reason").ifEmpty { null }?.let { ": $it" } ?: "") + ". You can try again."
                    return@LaunchedEffect
                }
                "pending" -> unknownNote = "The payment is still in progress…"
                else -> if (!wallet.can("list_transactions")) {
                    unknownNote = "This connection cannot list transactions, so the app cannot check. Look in the wallet before paying again."
                    return@LaunchedEffect
                }
            }
            delay(5_000)
        }
        unknownNote = "Still no result. Check Transactions before paying again."
    }

    val description: String? = when (target) {
        is PayTarget.Invoice -> target.invoice.description
        is PayTarget.Offer -> target.offer.description
        is PayTarget.LnurlTarget -> target.pay.description
    }
    val noteLimit: Int = when (target) {
        is PayTarget.Offer -> if (method.getOrNull() == "pay_invoice") 0 else 512
        is PayTarget.LnurlTarget -> target.pay.commentAllowed
        is PayTarget.Invoice -> 0
    }
    val warnings = buildList {
        method.exceptionOrNull()?.message?.let(::add)
        if (target is PayTarget.Invoice && target.invoice.isExpired()) add("This invoice has expired")
        val walletNet = normalizeNetwork(wallet.network)
        val invoiceNet = (target as? PayTarget.Invoice)?.invoice?.network
        val offerNets = (target as? PayTarget.Offer)?.offer?.chains
        if (walletNet != null && invoiceNet != null && normalizeNetwork(invoiceNet) != walletNet) {
            add("This invoice is for $invoiceNet; the wallet is on ${wallet.network}")
        }
        if (walletNet != null && offerNets != null && offerNets.none { normalizeNetwork(it) == walletNet }) {
            add("This offer is for ${offerNets.joinToString()}; the wallet is on ${wallet.network}")
        }
        (target as? PayTarget.Offer)?.offer?.let { o ->
            if (o.currency != null) add("Priced in ${o.currency}: the wallet converts it to ${Units.name()} at its own rate, which can differ from the estimate")
            o.absoluteExpiry?.let { if (it < System.currentTimeMillis() / 1000) add("This offer has expired") }
        }
    }
    val needsAmount = fixed == null && fiatOffer == null
    val lnurlRange = (target as? PayTarget.LnurlTarget)?.pay?.let { p ->
        if (p.minSendableMsat != p.maxSendableMsat) "${formatSats(p.minSendableMsat / 1000)} – ${formatSats(p.maxSendableMsat / 1000)}" else null
    }
    val balance = balances[wallet.id]

    AppScreen("Confirm payment", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (fixed != null) {
                Box(Modifier.fillMaxWidth().padding(vertical = 16.dp), contentAlignment = Alignment.Center) { AmountDisplay(fixed) }
            } else if (fiatOffer != null) {
                Column(Modifier.fillMaxWidth().padding(vertical = 16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(Fiat.formatMinor(fiatOffer.currencyAmount ?: 0, fiatOffer.currency!!), style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                    Text(
                        fiatEstimate?.let { "≈ ${formatSats(it)} at the current rate" } ?: "No exchange rate for ${fiatOffer.currency}: the amount in ${Units.name()} is unknown",
                        style = MaterialTheme.typography.titleMedium,
                        color = if (fiatEstimate == null) Danger else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else if (needsAmount) {
                AmountInput(amount, { amount = it }, supporting = lnurlRange)
            }
            Section {
                DetailRow("To", target.recipient ?: kindLabel(target))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) {
                        DetailRow("Type", kindLabel(target) + if (target is PayTarget.Offer && method.getOrNull() == "pay_invoice") " (paid with its invoice)" else "")
                    }
                    if (lnurl != null) {
                        MiniSwitch(
                            listOf("BIP-353", "LNURL"),
                            selected = if (target === lnurl) 1 else 0,
                            // Not after a payment whose result is unknown: the other way could pay twice.
                            enabled = !paying && unknown == null,
                            modifier = Modifier.padding(end = 16.dp),
                        ) {
                            viaLnurl = it == 1
                            error = null
                        }
                    }
                }
                if (target.dnssec) {
                    Row(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(AppIcons.Verified, null, Modifier.size(18.dp), tint = Positive)
                        Spacer(Modifier.width(6.dp))
                        Text("Payment record verified with DNSSEC", style = MaterialTheme.typography.bodyMedium, color = Positive)
                    }
                }
                if (!description.isNullOrBlank()) DetailRow("Description", description)
                (target as? PayTarget.Offer)?.offer?.issuer?.let { DetailRow("Issuer", it) }
                val canChange = wallets.size > 1 && !paying && unknown == null
                Row(
                    Modifier.fillMaxWidth()
                        .let { if (canChange) it.clickable { picking = true } else it }
                        .padding(horizontal = 16.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("From", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            // As in Home's wallet switcher.
                            Icon(AppIcons.Wallet, null, Modifier.size(18.dp), tint = Teal)
                            Spacer(Modifier.width(8.dp))
                            Text(wallet.name + (balance?.let { " · ${formatSats(it)}" } ?: ""), style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                    if (canChange) {
                        Box(
                            Modifier.size(30.dp).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHighest),
                            contentAlignment = Alignment.Center,
                        ) { Icon(Icons.Default.KeyboardArrowDown, "Choose another wallet", Modifier.size(20.dp)) }
                    }
                }
            }
            if (noteLimit > 0) {
                OutlinedTextField(
                    value = note.take(noteLimit),
                    onValueChange = { note = it.take(noteLimit) },
                    label = { Text(if (target is PayTarget.Offer) "Note to the recipient" else "Comment") },
                    modifier = Modifier.fillMaxWidth(),
                    maxLines = 3,
                )
            }
            if (fiatOffer != null && fiatEstimate == null) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = fiatAck, onCheckedChange = { fiatAck = it })
                    Text("Pay without knowing the amount in ${Units.name()}", style = MaterialTheme.typography.bodyMedium)
                }
            }
            for (w in warnings) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Warning, null, Modifier.size(18.dp), tint = Tint.warn)
                    Spacer(Modifier.width(8.dp))
                    Text(w, style = MaterialTheme.typography.bodyMedium)
                }
            }
            val sats = fixed ?: fiatEstimate ?: amount
            if (balance != null && sats != null && sats > balance) {
                Text("More than the balance (${formatSats(balance)})", color = Danger, style = MaterialTheme.typography.bodyMedium)
            }
            val budget = budgets[wallet.id]
            if (budget != null && sats != null && sats > budget.leftSats) {
                Text(
                    "More than this connection's remaining budget (${formatSats(budget.leftSats)} left); the wallet will refuse it",
                    color = Danger,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            ErrorText(error)
            if (unknown != null) {
                Surface(color = Tint.warnBg, shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text("Result unknown", style = MaterialTheme.typography.titleSmall)
                        Text(
                            "The wallet did not answer in time. The payment may still go through, so paying again could pay twice.",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                            Spacer(Modifier.width(8.dp))
                            Text(unknownNote, style = MaterialTheme.typography.bodySmall)
                        }
                        TextButton(onClick = { nav.reset(); nav.go(Route.Transactions) }) { Text("Open transactions") }
                    }
                }
                return@Column
            }
            GradientButton(
                onClick = {
                    paying = true
                    error = null
                    scope.launch {
                        // Settings → Security: fingerprint or screen lock first (above the limit, if one is set).
                        if (AppLock.paymentNeedsUnlock(sats)) {
                            val what = (sats?.let { "Pay ${formatSats(it)}" } ?: "Pay") + (target.recipient?.let { " to $it" } ?: "")
                            if (!AppLock.authenticate(ctx, "Confirm payment", what)) {
                                paying = false
                                return@launch
                            }
                        }
                        try {
                            val paid = payTarget(wallet, target, amount?.times(1000), note.take(noteLimit).ifBlank { null })
                            Wallets.paymentEvents.tryEmit(wallet.id)
                            nav.replace(Route.Paid(paid.amountMsat, paid.feesMsat, target.recipient))
                        } catch (e: PaymentOutcomeUnknown) {
                            unknown = e.lookup
                        } catch (e: Exception) {
                            error = e.message ?: "Payment failed"
                        }
                        paying = false
                    }
                },
                enabled = !paying && method.isSuccess && (!needsAmount || (amount ?: 0) > 0) && !(fiatOffer != null && fiatEstimate == null && !fiatAck),
                modifier = Modifier.fillMaxWidth().height(56.dp),
            ) {
                if (paying) {
                    CircularProgressIndicator(Modifier.size(20.dp), color = Color.White, strokeWidth = 2.dp)
                    Spacer(Modifier.width(12.dp))
                    Text("Paying…")
                } else {
                    val label = when {
                        fiatOffer != null -> "Pay ${Fiat.formatMinor(fiatOffer.currencyAmount ?: 0, fiatOffer.currency!!)}"
                        sats != null -> "Pay ${formatSats(sats)}"
                        else -> "Pay"
                    }
                    Text(label, style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }

    if (picking) {
        WalletPicker(
            target,
            wallet.id,
            onPick = { id ->
                chosenId = id
                error = null
                picking = false
            },
            onDismiss = { picking = false },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun WalletPicker(target: PayTarget, selectedId: String, onPick: (String) -> Unit, onDismiss: () -> Unit) {
    val wallets by Wallets.list.collectAsState()
    val balances by Wallets.balances.collectAsState()
    LaunchedEffect(Unit) { wallets.forEach { w -> launch { runCatching { Wallets.refreshBalance(w.id) } } } }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Text("Pay from", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp))
            for (w in wallets) {
                val why = payMethod(w, target).exceptionOrNull()?.message
                Row(
                    Modifier.fillMaxWidth()
                        .let { if (why == null) it.clickable { onPick(w.id) } else it }
                        .padding(horizontal = 24.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(AppIcons.Wallet, null, tint = if (why == null) Teal else MaterialTheme.colorScheme.outline)
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(
                            w.name,
                            style = MaterialTheme.typography.bodyLarge,
                            color = if (why == null) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            why ?: balances[w.id]?.let { formatSats(it) } ?: "…",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (w.id == selectedId) Icon(Icons.Default.Check, "Selected", tint = Teal)
                }
            }
        }
    }
}

/** Step 3: done. */
@Composable
fun PaidScreen(nav: Nav, amountMsat: Long, feesMsat: Long?, recipient: String?) {
    val ctx = LocalContext.current
    val donation = net.allod.wallet.Donate.isDonation(recipient)
    if (donation) LaunchedEffect(Unit) { net.allod.wallet.Donate.donated(ctx) }
    AppScreen("", onBack = null) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.weight(1f).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                SuccessMark()
                Spacer(Modifier.height(24.dp))
                Text("Paid", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(12.dp))
                AmountDisplay(amountMsat / 1000, big = false)
                recipient?.let {
                    Spacer(Modifier.height(8.dp))
                    Text("to $it", style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center)
                }
                feesMsat?.let {
                    Spacer(Modifier.height(4.dp))
                    Text("Fee: ${if (it < 1000 && it > 0) "$it msat" else formatSats(it / 1000)}", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (donation) {
                    Spacer(Modifier.height(20.dp))
                    Text("Thanks for supporting Allod ⚡", style = MaterialTheme.typography.titleMedium, color = Teal, textAlign = TextAlign.Center)
                }
            }
            GradientButton(onClick = nav::home, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Done") }
        }
    }
}

@Composable
fun SuccessMark() {
    Surface(shape = CircleShape, color = Tint.positiveBg, modifier = Modifier.size(112.dp)) {
        Box(contentAlignment = Alignment.Center) { Icon(Icons.Default.Check, null, Modifier.size(64.dp), tint = Positive) }
    }
}
