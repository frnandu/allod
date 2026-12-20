package net.allod.wallet.ui

import androidx.compose.material.icons.filled.Warning
import androidx.compose.ui.text.font.FontWeight
import net.allod.wallet.AppLock
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.animation.core.tween
import androidx.compose.ui.graphics.graphicsLayer
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.merge
import net.allod.wallet.pay.Bolt11
import net.allod.wallet.pay.tapLink
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import kotlinx.coroutines.delay
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.layout.Layout
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.draw.clip
import androidx.compose.ui.keepScreenOn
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
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.IconButton
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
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
import net.allod.wallet.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import net.allod.wallet.WalletEntry
import net.allod.wallet.BalanceView
import net.allod.wallet.Fiat
import net.allod.wallet.PAYMENT_RECEIVED
import net.allod.wallet.PaymentKey
import net.allod.wallet.Wallets
import net.allod.wallet.arrived
import net.allod.wallet.lookUp
import androidx.compose.runtime.rememberUpdatedState
import androidx.lifecycle.compose.LifecycleResumeEffect
import net.allod.wallet.checkMadeInvoice
import net.allod.wallet.checkMadeOffer

/** What Receive can show: one of the wallet's names, its BOLT12 offer, or a BOLT11 invoice. */
private sealed interface Code {
    data class Name(val address: String) : Code
    data object Offer : Code
    data object Invoice : Code
}

/** How long a tap's payment is awaited over the whole screen: time to enter an amount and confirm. */
private const val AWAIT_SECONDS = 90L

/** What a code was asked for (`sats` null: any amount), to never show it for anything else. */
private data class Asked(val code: Code, val sats: Long?, val description: String)

/** A code made here, and what the wallet can be asked about its payment by. */
private data class Made(val raw: String, val key: PaymentKey)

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
    // The amount as it was entered, when that was in fiat.
    var fiat by remember { mutableStateOf<String?>(null) }
    val code: Code = when {
        single || picked == null -> Code.Invoice
        amount == null || picked == Code.Offer -> picked
        canOffer -> Code.Offer
        else -> Code.Invoice
    }
    var description by remember { mutableStateOf("") }
    val made = remember { mutableStateMapOf<Asked, Made>() }
    val asked = Asked(code, amount, if (amount == null) "" else description.trim())
    val raw = made[asked]?.raw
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
                val r = client.makeOffer(a.sats, text)
                val offer = r.optString("offer").also { checkMadeOffer(wallet, it, a.sats, text) }
                Made(offer, PaymentKey(offerId = r.optString("offer_id").ifEmpty { null }))
            } else {
                val invoice = client.makeInvoice(a.sats, a.description).optString("invoice")
                Made(invoice, PaymentKey(paymentHash = checkMadeInvoice(wallet, invoice, a.sats, a.description).paymentHash))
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
        fiat = null
        cleared++
    }
    val openInvoice = canInvoice && code == Code.Invoice && amount == null && !amountNeeded
    LaunchedEffect(openInvoice, raw == null) { if (openInvoice && raw == null) make(asked) }

    // Payments that arrive while this screen is open (any of its codes).
    val openedAt = remember { System.currentTimeMillis() / 1000 - 5 }
    var received by remember { mutableStateOf<Long?>(null) }
    // When another phone last read the code by tap: its payment is likely seconds away.
    val tappedAt = remember { MutableStateFlow<Long?>(null) }
    val keptOffer = PaymentKey(offerId = wallet.offerId, isNew = false)
    val keys by rememberUpdatedState(made.values.map { it.key } + keptOffer)
    val entry by rememberUpdatedState(wallet)
    // Whether a payment of the shown code would be noticed here. A name's invoices are made
    // elsewhere, so only a notification can tell of those.
    val noticed = wallet.notifies(PAYMENT_RECEIVED) || when {
        code is Code.Name -> false
        code == Code.Offer && amount == null -> keptOffer.canLookUp(wallet)
        else -> (made[asked]?.key ?: if (code == Code.Offer) PaymentKey(offerId = "") else PaymentKey(paymentHash = "")).canLookUp(wallet)
    }
    val resumes = remember { MutableStateFlow(0) }
    LifecycleResumeEffect(Unit) {
        resumes.value++
        onPauseOrDispose {}
    }

    LaunchedEffect(wallet.id) {
        // Whether it sends notifications can have changed, or was never asked.
        launch { Wallets.refreshInfo(wallet.id) }
        launch {
            val n = Wallets.notices.first { it.walletId == wallet.id && it.type == PAYMENT_RECEIVED && arrived(it.payment, keys, openedAt) }
            received = n.payment.optLong("amount") / 1000
        }
        // The codes are looked up only while no notification can come: the connection gets none,
        // or its relays are away. Once after such a gap too (Android also closes the sockets of
        // an app in the background), as what was sent meanwhile is lost.
        var gap = false
        var seen = resumes.value
        while (received == null) {
            val listening = entry.notifies(PAYMENT_RECEIVED) && Wallets.existingClient(wallet.id)?.online() == true
            val resumed = resumes.value
            if (!listening || gap || resumed != seen) {
                val answers = keys.filter { it.canLookUp(entry) }.map { key -> runCatching { lookUp(entry, key) } }
                val tx = answers.firstNotNullOfOrNull { it.getOrNull()?.takeIf { tx -> arrived(tx, keys, openedAt) } }
                if (tx != null && received == null) {
                    received = tx.optLong("amount") / 1000
                    Wallets.paymentEvents.tryEmit(wallet.id)
                }
                gap = !listening || answers.any { it.isFailure }
            }
            seen = resumed
            // Every second for a while after a tap, so the amount arrives here as it leaves the
            // other phone.
            val tap = tappedAt.value
            val soon = tap != null && System.currentTimeMillis() - tap < AWAIT_SECONDS * 1000
            withTimeoutOrNull(if (soon) 1_000 else 4_000) {
                merge(resumes.filter { it != resumed }, tappedAt.filter { it != tap }).first()
            }
        }
    }

    val animate = animationsEnabled(LocalContext.current)
    // Another phone has the code: its payment is awaited over the whole screen, unless this
    // connection cannot see it arrive. The code stays underneath, where that phone may still be
    // reading it.
    var awaiting by remember { mutableStateOf(false) }
    var left by remember { mutableStateOf(AWAIT_SECONDS) }
    // Waited in vain: what has come in melts, and it is said so, until the next tap.
    var late by remember { mutableStateOf(false) }
    val lastTap by tappedAt.collectAsState()
    LaunchedEffect(awaiting, lastTap) {
        left = AWAIT_SECONDS
        if (!awaiting) return@LaunchedEffect
        late = false
        while (left > 0) {
            delay(1000)
            left--
        }
        // A payment that comes later is still noticed, and shown arriving.
        if (received == null) late = true
    }
    val onTap = {
        tappedAt.value = System.currentTimeMillis()
        late = false
        awaiting = animate && noticed
    }
    // What came in is written as it was asked for; when no amount was, in the currency chosen on Home.
    val written = remember(received, fiat) {
        val sats = received
        when {
            sats == null || sats == amount -> fiat
            amount == null -> BalanceView.fiat(sats)
            else -> fiat?.let { Fiat.formatSats(sats) }
        }
    }
    val arriving = awaiting || animate && received != null && tappedAt.value != null
    // A code waiting to be paid stays on screen: the phone must not go dark in front of the payer.
    val awake = if (received == null) Modifier.keepScreenOn() else Modifier
    if (!arriving || received == null) Box((if (arriving) Modifier.clearAndSetSemantics {} else Modifier).then(awake)) {
        AppScreen("Receive", onBack = nav::back) { padding ->
            if (received != null) {
                CenteredColumn(padding) {
                    SuccessMark(haptic = true)
                    Spacer(Modifier.height(24.dp))
                    Text("Received", style = MaterialTheme.typography.headlineSmall)
                    Spacer(Modifier.height(12.dp))
                    AmountDisplay(received!!, big = false, fiat = written)
                    Spacer(Modifier.height(32.dp))
                    GradientButton(onClick = nav::home, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Done") }
                }
                return@AppScreen
            }
            if (reusable.isEmpty() && !canInvoice) {
                Box(Modifier.padding(padding).padding(20.dp)) { ErrorText("This connection is not allowed to receive payments.") }
                return@AppScreen
            }
            FitColumn(Modifier.fillMaxSize().padding(padding)) {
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
                        AmountInput(null, { amount = it }, optional = !single || !amountNeeded, compact = raw != null, onDone = ::create, onFiat = { fiat = it })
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
                val waiting = noticed
                when {
                    // The button above names it, when there is one.
                    code is Code.Name -> NamePane(names.first { it.address == code.address }, waiting, named = reusable.size > 1, onTap)
                    code == Code.Offer && amount == null -> OfferPane(wallet, waiting, onTap)
                    raw != null && code == Code.Offer ->
                        CodePane(raw, "BOLT12 offer", waiting, onTap, asked.description.ifEmpty { null }, onNew = { made.remove(asked) })
                    raw != null -> {
                        val left = secondsLeft(raw)
                        if (left > 0) {
                            CodePane(raw, "Lightning invoice", waiting, onTap, asked.description.ifEmpty { null }, left = left, onNew = { made.remove(asked) })
                        } else {
                            ExpiredPane(raw, making, makeError) { scope.launch { make(asked) } }
                        }
                    }
                    openInvoice -> CircularProgressIndicator()
                    else -> {
                        NoteInput(description, { description = it }, hint = "Add a description", limit = 300)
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
            }
        }
    }
    AnimatedVisibility(arriving, enter = fadeIn(tween(350)), exit = fadeOut(tween(200))) {
        val expired = remember(raw, late) { code == Code.Invoice && raw != null && Bolt11.decode(raw).isExpired() }
        val why = when {
            !late -> null
            expired -> "The invoice expired before it was paid. Make a new one and tap again."
            // The payer's wallet tells nobody else what went wrong.
            else -> "Nothing came in within $AWAIT_SECONDS seconds of the tap. The other wallet may have failed to pay, or still be trying: only that phone can tell.\n\nIf the payment comes later, it still shows here."
        }
        ArrivingPane(amount, written, received, left, why, onShowCode = { awaiting = false }, onDone = nav::home)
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

/**
 * After another phone tapped this one: the amount (`expected`, if the code had one; `fiat`: as it
 * is written, if in fiat) unfilled, with the first grains coming in, until the payment is there
 * (`received`); then the rest of it comes in and it is confirmed. `left`: for how many seconds it
 * is still awaited. `late`: why it is not anymore; what had come in melts, and then this is said.
 */
@Composable
internal fun ArrivingPane(expected: Long?, fiat: String?, received: Long?, left: Long, late: String?, onShowCode: () -> Unit, onDone: () -> Unit) {
    val haptics = LocalHapticFeedback.current
    var settled by remember { mutableStateOf(false) }
    val rest by animateFloatAsState(if (settled) 1f else 0f, tween(450))
    val everWaited = remember { received == null }
    // `fiat` is about what came in once that is there.
    val asked = remember { fiat }
    val onSettled = {
        settled = true
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
    }
    var melted by remember(late) { mutableStateOf(false) }
    val onMelted = { melted = true }
    BackHandler(enabled = received == null, onBack = onShowCode)
    // No title bar: the amount comes in over the screen's top edge.
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        val button = @Composable {
            if (received == null) {
                GradientOutlinedButton(onClick = onShowCode, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text("Show the code") }
            } else {
                // Nothing to be done with until the check mark and "Received" are there.
                val done = rest == 1f
                GradientButton(onClick = onDone, enabled = done, modifier = Modifier.fillMaxWidth().height(52.dp)) { Text(if (done) "Done" else "Receiving…") }
            }
        }
        if (late != null && melted && received == null) {
            Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Column(Modifier.weight(1f).fillMaxWidth().fadesIn(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                    Surface(shape = CircleShape, color = Tint.warnBg, modifier = Modifier.size(112.dp)) {
                        Box(contentAlignment = Alignment.Center) { Icon(Icons.Default.Warning, null, Modifier.size(56.dp), tint = Tint.warn) }
                    }
                    Spacer(Modifier.height(24.dp))
                    Text("No payment arrived", style = MaterialTheme.typography.headlineSmall)
                    Spacer(Modifier.height(12.dp))
                    Text(late, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center)
                }
                button()
            }
        } else AmountInTheMiddle(
            above = {
                Column(Modifier.graphicsLayer { alpha = rest }, horizontalAlignment = Alignment.CenterHorizontally) {
                    // Faded in with the rest, and tapped by the phone already (onSettled).
                    SuccessMark(pop = false)
                    Spacer(Modifier.height(24.dp))
                    Text(if (settled) "Received" else "", style = MaterialTheme.typography.headlineSmall)
                }
            },
            below = {
                if (received == null && late == null) {
                    Text(
                        "Waiting for the payment…" + if (left > 15) "" else "\n${countdown(left)} left",
                        textAlign = TextAlign.Center,
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
            bottom = button,
        ) {
            // As high as an amount, for the bolt that stands for one.
            Box(Modifier.heightIn(min = 108.dp), contentAlignment = Alignment.Center) {
                val asAsked = received == null || received == expected
                // One that comes after all has nothing to go on from: it arrives as a whole.
                val afterAll = late != null && received != null
                key(afterAll) {
                    val waited = everWaited && !afterAll
                    val unpaid = if (late != null) Travel.MELTS else Travel.WAITING
                    if (expected != null && (asAsked || waited)) {
                        val travel = if (received == null) unpaid else if (asAsked) Travel.ARRIVES else Travel.GIVES_WAY
                        TravelingAmount(expected, asked, travel, onEnd = if (received == null) onMelted else onSettled)
                    } else if (waited) {
                        TravelingUnknown(if (received == null) unpaid else Travel.GIVES_WAY, onEnd = onMelted)
                    }
                    // Not known before, or not what was asked for.
                    if (received != null && !asAsked) TravelingAmount(received, fiat, Travel.ARRIVES, hurried = waited, onEnd = onSettled)
                }
            }
        }
        if (received == null) {
            Box(Modifier.fillMaxSize().padding(4.dp)) {
                IconButton(onClick = onShowCode) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back to the code") }
            }
        }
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
    AppBottomSheet(onDismissRequest = onDismiss) {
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

/**
 * Centered rows that fit the screen: the QR code (marked [QR]) is as big as the others leave room
 * for, so that nothing to be seen while waiting is below the edge. When even the smallest code
 * that still scans well does not fit (large text, the keyboard open) it scrolls.
 */
@Composable
private fun FitColumn(modifier: Modifier, content: @Composable () -> Unit) {
    BoxWithConstraints(modifier) {
        val room = maxHeight - 8.dp - 16.dp
        Layout(content, Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, top = 8.dp, bottom = 16.dp)) { rows, constraints ->
            val width = constraints.maxWidth
            val others = rows.associateWith { if (it.layoutId == QR) null else it.measure(Constraints(maxWidth = width)) }
            val gaps = rows.size - 1
            val left = room.roundToPx() - others.values.sumOf { it?.height ?: 0 }
            val needed = if (rows.any { it.layoutId == QR }) MIN_QR else 0.dp
            val gap = (if (left - gaps * 16.dp.roundToPx() >= needed.roundToPx()) 16.dp else 8.dp).roundToPx()
            val side = (left - gaps * gap).coerceIn(MIN_QR.roundToPx(), MAX_QR.roundToPx()).coerceAtMost(width)
            val placed = rows.map { others[it] ?: it.measure(Constraints.fixed(side, side)) }
            layout(width, placed.sumOf { it.height } + gap * gaps.coerceAtLeast(0)) {
                var y = 0
                for (p in placed) {
                    p.placeRelative((width - p.width) / 2, y)
                    y += p.height + gap
                }
            }
        }
    }
}

private const val QR = "qr"
private val MIN_QR = 180.dp
private val MAX_QR = 320.dp

/** How long a BOLT11 invoice can still be paid, counting down; 0 once it expired. */
@Composable
private fun secondsLeft(invoice: String): Long {
    val bolt11 = remember(invoice) { Bolt11.decode(invoice) }
    // Never more than the invoice lasts: the wallet's clock may be ahead of this one.
    fun left() = (bolt11.expiresAt - System.currentTimeMillis() / 1000).coerceIn(0, bolt11.expirySecs)
    var left by remember(invoice) { mutableStateOf(left()) }
    LaunchedEffect(invoice) {
        while (left > 0) {
            delay(1000 - System.currentTimeMillis() % 1000)
            left = left()
        }
    }
    return left
}

/** "59:42", "23:59:41" or, from two days, "6 days". */
internal fun countdown(seconds: Long): String = when {
    seconds >= 2 * 86_400 -> "${seconds / 86_400} days"
    seconds >= 3600 -> "%d:%02d:%02d".format(java.util.Locale.ROOT, seconds / 3600, seconds / 60 % 60, seconds % 60)
    else -> "%d:%02d".format(java.util.Locale.ROOT, seconds / 60, seconds % 60)
}

/** An invoice that can no longer be paid: its code faded out, and a new one for the same in its place. */
@Composable
private fun ExpiredPane(code: String, making: Boolean, error: String?, onNew: () -> Unit) {
    Box(Modifier.layoutId(QR), contentAlignment = Alignment.Center) {
        QrCode(code, Modifier.fillMaxSize())
        // On the code's white card, in the dark theme too.
        Box(Modifier.fillMaxSize().clip(RoundedCornerShape(20.dp)).background(Color.White.copy(alpha = 0.94f)))
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Invoice expired", style = MaterialTheme.typography.titleMedium, color = Color(0xFF1A2025))
            GradientButton(onClick = onNew, enabled = !making) { Text("New invoice") }
        }
    }
    ErrorText(error)
}

/**
 * A code to be paid and what to do with it. `title`: what it is, in the owner's words (the
 * description, the address), unlike `hint` and the status line, which are the app's. `left`: the
 * seconds until it expires. `onTap`: another phone read it over NFC.
 */
@Composable
private fun CodePane(
    code: String,
    label: String,
    waiting: Boolean,
    onTap: () -> Unit,
    title: String? = null,
    hint: String? = null,
    left: Long? = null,
    onNew: (() -> Unit)? = null,
) {
    val ctx = LocalContext.current
    val locked by AppLock.locked.collectAsState()
    var read by remember(code) { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val nfc = rememberTapToReceive(tapLink(code).takeIf { !locked }) {
        if (TapLight.flash()) haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        read = true
        onTap()
    }
    QrCode(code, Modifier.layoutId(QR))
    if (title != null) {
        Text(
            title,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
    if (hint != null) {
        Text(hint, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
    if (waiting || left != null) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (waiting) {
                CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp)
                Spacer(Modifier.width(8.dp))
            }
            val time = left?.let(::countdown)
            Text(
                if (!waiting) "Expires in $time" else "Waiting for a payment" + if (time != null) ", $time left" else "",
                // Digits of one width, so the line does not move as they count down.
                style = MaterialTheme.typography.bodySmall.copy(fontFeatureSettings = "tnum"),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    if (nfc != Nfc.NONE) {
        Row(
            Modifier.clip(CircleShape)
                .then(if (nfc == Nfc.OFF) Modifier.clickable(role = Role.Button) { openNfcSettings(ctx) } else Modifier)
                .padding(horizontal = 8.dp, vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(AppIcons.Nfc, null, Modifier.size(16.dp), tint = if (nfc == Nfc.ON) Teal else MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.width(6.dp))
            Text(
                when {
                    nfc == Nfc.OFF -> "Turn on NFC to be paid by tap"
                    read -> "The other phone has the code"
                    else -> "Or hold the payer's phone to the back of this one"
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        var copied by rememberCopied()
        GradientOutlinedButton(onClick = { copyText(ctx, label, code); copied = true }) {
            Icon(if (copied) Icons.Default.Check else AppIcons.Copy, null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text(if (copied) "Copied" else "Copy")
        }
        GradientOutlinedButton(onClick = { shareText(ctx, code) }) {
            Icon(Icons.Default.Share, null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Share")
        }
        if (onNew != null) {
            GradientOutlinedButton(onClick = onNew, modifier = Modifier.width(48.dp), contentPadding = PaddingValues(0.dp)) {
                Icon(Icons.Default.Refresh, "New code", Modifier.size(20.dp))
            }
        }
    }
}

/** One of the wallet's names: its Lightning address, or a ₿name. `named`: already said which. */
@Composable
private fun NamePane(name: WalletAddress, waiting: Boolean, named: Boolean, onTap: () -> Unit) {
    if (name.lnurl) {
        CodePane(name.address, "Lightning address", waiting, onTap, name.address.takeIf { !named })
    } else {
        val who = "Payers need a wallet that knows ₿names."
        CodePane(name.shown, "BIP-353 name", waiting, onTap, name.shown.takeIf { !named }, hint = who)
    }
}

/** A reusable amountless BOLT12 offer, made once per wallet and kept. */
@Composable
private fun OfferPane(wallet: WalletEntry, waiting: Boolean, onTap: () -> Unit) {
    val scope = rememberCoroutineScope()
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    suspend fun make() {
        busy = true
        error = null
        try {
            val r = Wallets.client(wallet.id)!!.makeOffer(null, "")
            val offer = r.optString("offer")
            require(offer.isNotEmpty()) { "The wallet returned no offer" }
            checkMadeOffer(wallet, offer)
            Wallets.update(wallet.id) { it.copy(offer = offer, offerId = r.optString("offer_id").ifEmpty { null }) }
        } catch (e: Exception) {
            error = e.message
        }
        busy = false
    }
    // A kept offer is checked again (network, expiry): make a new one if it no longer fits.
    val keptOk = remember(wallet.offer, wallet.network) { wallet.offer?.let { runCatching { checkMadeOffer(wallet, it) }.isSuccess } ?: false }
    LaunchedEffect(wallet.id) { if (!keptOk) make() }
    val offer = wallet.offer?.takeIf { keptOk }
    when {
        offer != null -> CodePane(offer, "BOLT12 offer", waiting, onTap, onNew = { if (!busy) scope.launch { make() } })
        busy -> CircularProgressIndicator()
    }
    ErrorText(error)
}
