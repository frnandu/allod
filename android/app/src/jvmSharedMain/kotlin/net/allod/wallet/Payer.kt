package net.allod.wallet

import net.allod.wallet.pay.Bolt11
import net.allod.wallet.pay.Bolt12Offer
import net.allod.wallet.pay.Lnurl
import net.allod.wallet.pay.cleanText
import net.allod.wallet.pay.normalizeNetwork
import net.allod.wallet.pay.PayTarget
import net.allod.wallet.pay.UnsupportedPayment
import org.json.JSONObject

data class PaidResult(val amountMsat: Long, val feesMsat: Long?, val preimage: String?)

/**
 * The wallet did not answer in time, or said that it is still paying: the payment may or may not
 * go through. Paying again could pay twice, so the UI must look it up ([findPayment]) instead.
 */
class PaymentOutcomeUnknown(val lookup: PaymentLookup, cause: Throwable? = null) :
    Exception("The wallet has not confirmed the payment. It may still go through.", cause)

/** What identifies a payment: its hash, or the offer it paid. */
data class PaymentLookup(val paymentHash: String?, val offer: String?, val startedAt: Long)

/** Which NWC method pays a target with this wallet, or why it cannot. */
fun payMethod(w: WalletEntry, t: PayTarget): Result<String> = when (t) {
    is PayTarget.Invoice, is PayTarget.LnurlTarget ->
        if (w.can("pay_invoice")) Result.success("pay_invoice")
        else Result.failure(UnsupportedPayment("This connection is not allowed to send payments"))
    is PayTarget.Offer -> w.offerMethod?.let { Result.success(it) }
        ?: if (t.fallback != null && w.can("pay_invoice")) Result.success("pay_invoice")
        else Result.failure(UnsupportedPayment("This wallet cannot pay BOLT12 offers"))
}

/**
 * Pays a resolved target from wallet `w`. `amountMsat` is what the user entered (ignored when
 * the request fixes the amount). Returns only once the wallet reports the payment as done;
 * throws [PaymentOutcomeUnknown] when it did not answer in time or is still at it.
 */
suspend fun payTarget(w: WalletEntry, t: PayTarget, amountMsat: Long?, note: String?): PaidResult {
    val client = Wallets.client(w.id) ?: error("wallet not connected")
    val method = payMethod(w, t).getOrThrow()
    val startedAt = System.currentTimeMillis() / 1000
    var lookup = PaymentLookup(null, null, startedAt)
    suspend fun guarded(call: suspend () -> JSONObject): JSONObject {
        val result = try {
            call()
        } catch (e: NwcException) {
            if (e.outcomeUnknown || e.saysStillPaying) throw PaymentOutcomeUnknown(lookup, e)
            // An error that does not say whether anything was sent: see what became of it.
            val found = if (e.saysNothingWasPaid || e.code == "RELAY") null else runCatching { findPayment(w, lookup) }.getOrNull()
            if (found?.optString("state") in listOf("pending", "settled")) throw PaymentOutcomeUnknown(lookup, e)
            throw e
        }
        return paidOrThrow(result, lookup)
    }
    val result = when (t) {
        is PayTarget.Invoice -> {
            require(!t.invoice.isExpired()) { "This invoice has expired" }
            val amount = if (t.invoice.amountMsat == null) requireNotNull(amountMsat) { "Enter an amount" } else null
            lookup = lookup.copy(paymentHash = t.invoice.paymentHash)
            guarded { client.payInvoice(t.invoice.raw, amount) }
        }
        is PayTarget.LnurlTarget -> {
            val amount = requireNotNull(t.fixedAmountMsat ?: amountMsat) { "Enter an amount" }
            val invoice = Lnurl.fetchInvoice(t.pay, amount, note)
            lookup = lookup.copy(paymentHash = invoice.paymentHash)
            guarded { client.payInvoice(invoice.raw) }
        }
        is PayTarget.Offer -> {
            val o = t.offer
            if (method == "pay_invoice") {
                lookup = lookup.copy(paymentHash = t.fallback!!.paymentHash)
                guarded { client.payInvoice(t.fallback.raw, if (t.fallback.amountMsat == null) amountMsat else null) }
            } else {
                // A fixed amount in bitcoin is the offer's; a fiat-priced offer is converted by the wallet.
                val amount = when {
                    o.amountMsat != null -> null
                    o.currency != null -> null
                    else -> requireNotNull(amountMsat) { "Enter an amount" }
                }
                lookup = lookup.copy(offer = o.raw)
                guarded { client.payOffer(o.raw, amount, note, method) }
            }
        }
    }
    val paid = result.optLong("amount").takeIf { it > 0 }
        ?: t.fixedAmountMsat ?: amountMsat ?: 0L
    val fees = if (result.has("fees_paid")) result.optLong("fees_paid") else null
    return PaidResult(paid, fees, result.optString("preimage").ifEmpty { null })
}

/** `result` of a request to pay, if it did: `pay` also answers for a payment that is not over yet. */
internal fun paidOrThrow(result: JSONObject, lookup: PaymentLookup): JSONObject = when (result.optString("state").lowercase()) {
    "pending" -> throw PaymentOutcomeUnknown(lookup)
    "failed" -> throw NwcException("PAYMENT_FAILED", result.optString("failure_reason").ifEmpty { "payment failed" })
    else -> result
}

/** Errors with which a wallet says that nothing was paid. */
private val NOTHING_PAID = setOf(
    "PAYMENT_FAILED", "INSUFFICIENT_BALANCE", "QUOTA_EXCEEDED", "FEE_LIMIT_EXCEEDED", "RATE_LIMITED", "RESTRICTED", "UNAUTHORIZED",
    "NOT_IMPLEMENTED", "BAD_REQUEST", "EXPIRED", "UNSUPPORTED_NETWORK", "UNSUPPORTED_ENCRYPTION", "UNSUPPORTED_PAYMENT_INSTRUCTION",
    "UNSUPPORTED_PAYMENT_TYPE",
)

private val NwcException.saysNothingWasPaid get() = code in NOTHING_PAID

/** Allod has no code of its own for "payment is still pending" and "already in progress". */
internal val NwcException.saysStillPaying: Boolean
    get() = !saysNothingWasPaid && listOf("still pending", "in progress").any { said.contains(it, ignoreCase = true) }

/**
 * Why a payment failed: `what` in the owner's words and, if it adds something, what the wallet
 * itself `said`. Not `certain`: the error leaves open whether anything was sent.
 */
data class PaymentFailure(val what: String, val said: String? = null, val certain: Boolean = true) {
    val title get() = if (certain) "Payment failed" else "Payment not confirmed"
    override fun toString() = listOfNotNull("$title. $what", said?.let { "The wallet said: $it" }).joinToString("\n")
}

fun paymentFailure(e: Throwable): PaymentFailure {
    // Found before anything was asked of the wallet: an expired invoice, a name's server that refuses.
    if (e !is NwcException) return PaymentFailure(e.message?.ifBlank { null } ?: "Something went wrong before the payment was sent.")
    val said = e.said.trim().take(300).ifEmpty { null }
    fun because(what: String) = PaymentFailure(what, said)
    return when (e.code) {
        "PAYMENT_FAILED" -> paymentFailure(e.said)
        "INSUFFICIENT_BALANCE" -> because("The wallet does not have enough for this amount and its fee.")
        "QUOTA_EXCEEDED" -> because("This is more than the connection's budget allows.")
        "FEE_LIMIT_EXCEEDED" -> because("No route was cheap enough for the fee limit.")
        "RATE_LIMITED" -> because("The wallet got too many requests. Wait a moment and try again.")
        "RESTRICTED", "UNAUTHORIZED" -> because("This connection is not allowed to make this payment.")
        "EXPIRED" -> because("The code has expired. Ask for a new one.")
        "UNSUPPORTED_NETWORK" -> because("The code is for another Bitcoin network than the wallet's.")
        "NOT_IMPLEMENTED", "UNSUPPORTED_PAYMENT_INSTRUCTION", "UNSUPPORTED_PAYMENT_TYPE" -> because("The wallet cannot pay this kind of code.")
        "BAD_REQUEST" -> because("The wallet did not accept the request.")
        // Most likely it never got there, but a relay's answer can get lost too.
        "RELAY" -> PaymentFailure("The wallet could not be reached. Check the internet connection, and look in Transactions before paying again.", certain = false)
        else -> when {
            e.said.contains("already been paid", ignoreCase = true) -> PaymentFailure("This invoice has already been paid.")
            else -> PaymentFailure("The wallet reported an error. Look in Transactions before paying again.", said, certain = false)
        }
    }
}

/** For a wallet's reason, which often is the bare name LDK or LND has for it. */
fun paymentFailure(reason: String?): PaymentFailure {
    val said = reason?.trim()?.take(300)?.ifEmpty { null }
    val name = said.orEmpty().lowercase().filter { it.isLetter() }
    val what = when {
        "routenotfound" in name || "noroute" in name ->
            "No route to the recipient was found. They may be offline, or have no channel with room for this amount."
        "retriesexhausted" in name -> "None of the routes tried got through. Trying again later, or a smaller amount, may help."
        "invoicerequestexpired" in name -> "The recipient did not answer the offer. They may be offline."
        "invoicerequestrejected" in name -> "The recipient did not accept the offer's request."
        "recipientrejected" in name || "incorrectpaymentdetails" in name -> "The recipient refused the payment."
        "expired" in name || "timeout" in name -> "The payment did not arrive in time and came back."
        "abandoned" in name || "canceled" in name || "cancelled" in name -> "The payment was canceled."
        else -> "The payment did not get through to the recipient."
    }
    return PaymentFailure(what, said.takeIf { name != "paymentfailed" })
}

/** Whether `tx` is the payment looked for. */
fun PaymentLookup.matches(tx: JSONObject): Boolean {
    if (tx.optString("type") == "incoming") return false
    val d = tx.optJSONObject("details") ?: JSONObject()
    val hash = tx.optString("payment_hash").ifEmpty { d.optString("payment_hash") }
    val paid = d.optString("offer").ifEmpty { tx.optString("offer") }
    return paymentHash != null && hash.equals(paymentHash, ignoreCase = true) ||
        offer != null && paid.equals(offer, ignoreCase = true)
}

/** Whether [findPayment] can find it over this connection. */
fun PaymentLookup.canFind(w: WalletEntry): Boolean =
    PaymentKey(paymentHash).canLookUp(w) || w.can("list_transactions")

/**
 * Looks for the payment a timed-out request may have made, by its payment hash. A wallet cannot
 * be asked for the payment of someone else's offer, so that one is looked for among the outgoing
 * transactions since the request started. Null when there is none (yet) or the connection may
 * not look.
 */
suspend fun findPayment(w: WalletEntry, l: PaymentLookup): JSONObject? {
    val since = l.startedAt - 120
    val key = PaymentKey(l.paymentHash)
    if (key.canLookUp(w)) {
        try {
            // An earlier attempt at the same invoice says nothing about this one.
            return lookUp(w, key)?.takeIf { l.matches(it) && it.optLong("created_at") >= since }
        } catch (e: NwcException) {
            // Several payments of one invoice: the newest is the one, below.
            if (e.code != "MULTIPLE_MATCHES") throw e
        }
    }
    if (!w.can("list_transactions")) return null
    val client = Wallets.client(w.id) ?: return null
    val page = client.request(
        "list_transactions",
        JSONObject().put("type", "outgoing").put("from", since).put("limit", 50).put("unpaid", true),
    )
    val list = page.optJSONArray("transactions") ?: return null
    return (0 until list.length()).map { list.getJSONObject(it) }.firstOrNull(l::matches)
}

/**
 * Checks an invoice the wallet made (`make_invoice`) before it is shown to a payer: the
 * amount (`sats` null: none, the payer chooses) and network asked for, and the description when
 * the invoice carries one.
 */
fun checkMadeInvoice(w: WalletEntry, raw: String, sats: Long?, description: String): Bolt11 {
    val inv = runCatching { Bolt11.decode(raw) }.getOrElse { throw IllegalStateException("The wallet returned an invalid invoice") }
    check(inv.amountMsat == sats?.times(1000)) { "The wallet's invoice is for ${amountName(inv.amountMsat)}, not ${amountName(sats?.times(1000))}" }
    normalizeNetwork(w.network)?.let { net ->
        check(normalizeNetwork(inv.network) == net) { "The wallet's invoice is for ${inv.network}, not ${w.network}" }
    }
    if (inv.description != null && description.isNotBlank()) {
        check(inv.description == cleanText(description, 640)) { "The wallet's invoice has a different description" }
    }
    check(!inv.isExpired()) { "The wallet's invoice has already expired" }
    return inv
}

private fun amountName(msat: Long?): String = msat?.let { formatSats(it / 1000) } ?: "any amount"

/**
 * Checks a reusable offer the wallet made (`make_offer`) before it is shown to a payer: the
 * amount (`sats` null: none, the payer chooses), network and description asked for.
 */
fun checkMadeOffer(w: WalletEntry, raw: String, sats: Long? = null, description: String = ""): Bolt12Offer {
    val offer = runCatching { Bolt12Offer.decode(raw) }.getOrElse { throw IllegalStateException("The wallet returned an invalid offer") }
    check(offer.currency == null) { "The wallet's offer is priced in ${offer.currency}" }
    check(offer.amountMsat == sats?.times(1000)) { "The wallet's offer is for ${amountName(offer.amountMsat)}, not ${amountName(sats?.times(1000))}" }
    if (offer.description != null && description.isNotBlank()) {
        check(offer.description == cleanText(description, 640)) { "The wallet's offer has a different description" }
    }
    normalizeNetwork(w.network)?.let { net ->
        check(offer.chains.any { normalizeNetwork(it) == net }) { "The wallet's offer is for ${offer.chains.joinToString()}, not ${w.network}" }
    }
    offer.absoluteExpiry?.let { check(it > System.currentTimeMillis() / 1000) { "The wallet's offer has already expired" } }
    return offer
}
