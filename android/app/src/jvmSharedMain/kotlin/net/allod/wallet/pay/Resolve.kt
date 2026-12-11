package net.allod.wallet.pay

/** What a pasted or scanned payment string pays, once resolved. */
sealed class PayTarget {
    /** Who is paid, as the user should see it: an address, `₿name`, or null for a bare invoice/offer. */
    abstract val recipient: String?

    /** True when the payment instructions came from a BIP-353 record that DNSSEC validated. */
    abstract val dnssec: Boolean

    /** Amount fixed by the request (invoice, offer, or the URI's `amount`), if any. */
    abstract val fixedAmountMsat: Long?

    data class Invoice(
        val invoice: Bolt11,
        override val recipient: String? = null,
        override val dnssec: Boolean = false,
    ) : PayTarget() {
        override val fixedAmountMsat get() = invoice.amountMsat
    }

    data class Offer(
        val offer: Bolt12Offer,
        /** BOLT11 invoice from the same URI, for wallets that cannot pay offers. */
        val fallback: Bolt11? = null,
        val uriAmountMsat: Long? = null,
        override val recipient: String? = null,
        override val dnssec: Boolean = false,
    ) : PayTarget() {
        override val fixedAmountMsat get() = offer.amountMsat
    }

    data class LnurlTarget(
        val pay: LnurlPay,
        override val recipient: String? = pay.identifier ?: pay.domain,
        override val dnssec: Boolean = false,
    ) : PayTarget() {
        override val fixedAmountMsat
            get() = pay.minSendableMsat.takeIf { it == pay.maxSendableMsat }
    }
}

class UnsupportedPayment(message: String) : Exception(message)

/** Turns any supported payment string into a [PayTarget]. */
class PaymentResolver(private val bip353: Bip353Resolver) {

    suspend fun resolve(input: String): PayTarget {
        val s = input.trim().removePrefix("lightning:").removePrefix("LIGHTNING:").trim()
        require(s.isNotEmpty()) { "Nothing to pay" }
        return when {
            Bip321.looksLike(s) -> fromUri(Bip321.parse(s), recipient = null, dnssec = false)
            Bolt12Offer.looksLike(s) -> PayTarget.Offer(Bolt12Offer.decode(s))
            Bolt11.looksLike(s) -> PayTarget.Invoice(Bolt11.decode(s))
            Lnurl.urlOf(s) != null -> PayTarget.LnurlTarget(Lnurl.fetchPay(Lnurl.urlOf(s)!!, null))
            else -> {
                val name = HumanName.parse(s)
                    ?: throw UnsupportedPayment("Not a Lightning invoice, BOLT12 offer, Lightning address, BIP-353 name or bitcoin: URI")
                fromName(name)
            }
        }
    }

    /**
     * `₿user@domain` must be a BIP-353 name. A bare `user@domain` is tried as BIP-353
     * first and falls back to a Lightning address (LNURL) when DNS has no record.
     */
    private suspend fun fromName(name: HumanName): PayTarget {
        val result = try {
            bip353.resolve(name)
        } catch (e: Bip353Exception) {
            if (e.kind == Bip353Exception.Kind.LOOKUP && !name.explicit) null else throw e
        }
        return when (result) {
            is Bip353Result.Found -> {
                val uri = runCatching { Bip321.parse(result.uri) }.getOrElse {
                    throw UnsupportedPayment("The payment record of ${name.address} is not a valid bitcoin: URI (${it.message})")
                }
                fromUri(uri, recipient = "₿${name.address}", dnssec = true)
            }
            Bip353Result.NotFound, null -> {
                if (name.explicit) throw UnsupportedPayment("₿${name.address} has no BIP-353 payment record")
                PayTarget.LnurlTarget(Lnurl.fetchPay(Lnurl.addressUrl(name.user, name.domain), name.address))
            }
        }
    }

    private suspend fun fromUri(uri: Bip321, recipient: String?, dnssec: Boolean): PayTarget {
        val bolt11 = uri.lightning?.takeIf(Bolt11::looksLike)?.let { runCatching { Bolt11.decode(it) }.getOrNull() }
        uri.offer?.let { lno ->
            val offer = Bolt12Offer.decode(lno)
            return PayTarget.Offer(offer, bolt11, uri.amountMsat, recipient ?: uri.label, dnssec)
        }
        bolt11?.let { return PayTarget.Invoice(it, recipient ?: uri.label, dnssec) }
        uri.lightning?.let(Lnurl::urlOf)?.let { url ->
            val pay = Lnurl.fetchPay(url, null)
            return PayTarget.LnurlTarget(pay, recipient ?: pay.identifier ?: pay.domain, dnssec)
        }
        if (uri.address != null) {
            throw UnsupportedPayment("This only takes on-chain payments, which a Nostr Wallet Connect wallet cannot send")
        }
        throw UnsupportedPayment("The bitcoin: URI has no payment instruction")
    }
}
