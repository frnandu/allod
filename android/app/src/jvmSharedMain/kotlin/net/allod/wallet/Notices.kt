package net.allod.wallet

import org.json.JSONObject

const val PAYMENT_RECEIVED = "payment_received"
const val PAYMENT_SENT = "payment_sent"

/** A notification a wallet sent (NIP-47), over its relays or by push: `payment` as in a lookup. */
class Notice(val walletId: String, val type: String, val payment: JSONObject)

/**
 * What a wallet can be asked about a payment by: the hash of an invoice, or the id of an offer.
 * `isNew`: made for the payer at hand, so whatever pays it is the payment waited for.
 */
data class PaymentKey(val paymentHash: String? = null, val offerId: String? = null, val isNew: Boolean = true) {
    /** Whether this connection may look it up. */
    fun canLookUp(w: WalletEntry): Boolean = when {
        paymentHash != null -> w.can("lookup_payment") || w.can("lookup_invoice")
        offerId != null -> w.can("lookup_payment")
        else -> false
    }

    internal fun matches(payment: JSONObject): Boolean {
        val details = payment.optJSONObject("details")
        fun field(name: String) = payment.optString(name).ifEmpty { details?.optString(name).orEmpty() }
        return paymentHash != null && field("payment_hash").equals(paymentHash, ignoreCase = true) ||
            offerId != null && field("offer_id").equals(offerId, ignoreCase = true)
    }
}

/**
 * Whether `payment` is money that came in for a payee waiting since `since` (seconds): one of the
 * codes made for it, or anything else settled since. A relay or push service may deliver an older
 * notification late; that one is not it, and neither is one that does not say when it settled.
 */
fun arrived(payment: JSONObject, codes: Collection<PaymentKey>, since: Long): Boolean {
    if (payment.optString("type") == "outgoing") return false
    val settledAt = payment.optLong("settled_at")
    val state = payment.optString("state")
    if (if (state.isEmpty()) settledAt <= 0 else state != "settled") return false
    return settledAt >= since || codes.any { it.isNew && it.matches(payment) }
}

/** Asks the wallet for one payment (`lookup_payment`, or `lookup_invoice` where that is all it has); null: none. */
suspend fun lookUp(w: WalletEntry, key: PaymentKey): JSONObject? {
    if (!key.canLookUp(w)) return null
    val client = Wallets.client(w.id) ?: return null
    return try {
        if (w.can("lookup_payment")) client.lookupPayment(key.paymentHash, key.offerId) else client.lookupInvoice(key.paymentHash!!)
    } catch (e: NwcException) {
        if (e.code == "NOT_FOUND") null else throw e
    }
}
