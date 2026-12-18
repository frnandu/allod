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
 * The wallet did not answer in time: the payment may or may not have gone through. Paying
 * again could pay twice, so the UI must look it up ([findPayment]) instead.
 */
class PaymentOutcomeUnknown(val lookup: PaymentLookup, cause: Throwable) :
    Exception("The wallet did not confirm the payment in time. It may still go through.", cause)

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
 * throws [PaymentOutcomeUnknown] when it did not answer in time.
 */
suspend fun payTarget(w: WalletEntry, t: PayTarget, amountMsat: Long?, note: String?): PaidResult {
    val client = Wallets.client(w.id) ?: error("wallet not connected")
    val method = payMethod(w, t).getOrThrow()
    val startedAt = System.currentTimeMillis() / 1000
    var lookup = PaymentLookup(null, null, startedAt)
    suspend fun guarded(call: suspend () -> JSONObject): JSONObject = try {
        call()
    } catch (e: NwcException) {
        if (e.outcomeUnknown) throw PaymentOutcomeUnknown(lookup, e) else throw e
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
