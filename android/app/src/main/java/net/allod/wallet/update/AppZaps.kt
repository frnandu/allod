package net.allod.wallet.update

import java.security.MessageDigest
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import net.allod.wallet.pay.HumanName
import net.allod.wallet.pay.Lnurl
import net.allod.wallet.pay.LnurlPay
import net.allod.wallet.pay.PayTarget
import net.allod.wallet.pay.Bolt11
import net.allod.wallet.pay.toHex
import org.json.JSONObject
import rust.nostr.sdk.Alphabet
import rust.nostr.sdk.ClientBuilder
import rust.nostr.sdk.Event
import rust.nostr.sdk.EventBuilder
import rust.nostr.sdk.Filter
import rust.nostr.sdk.Keys
import rust.nostr.sdk.Kind
import rust.nostr.sdk.PublicKey
import rust.nostr.sdk.RelayUrl
import rust.nostr.sdk.SingleLetterTag
import rust.nostr.sdk.Tag

/** Sats zapped to the app (as Zapstore counts them) and how many zaps. */
data class ZapTotal(val sats: Long, val count: Int)

/**
 * NIP-57 zaps to this app, as Zapstore shows them: zaps to the publisher's Lightning address
 * with an `a` tag for the app (`32267:<publisher>:me.allod`).
 *
 * Anyone can publish a receipt, so only receipts signed by the address's own zap key
 * (`nostrPubkey` of its LNURL endpoint) count, each invoice once. Zaps sent from here are
 * anonymous: the zap request is signed with a new throwaway key each time.
 */
object AppZaps {
    /** Where receipts are published and looked for. */
    val RELAYS = listOf("wss://relay.zapstore.dev", "wss://relay.primal.net", "wss://relay.damus.io", "wss://nos.lol")

    /** Used when the publisher's profile cannot be read. */
    private const val FALLBACK_ADDRESS = "sats@allod.me"

    val coordinate get() = "${Nip82.KIND_APP}:${Updater.PUBLISHER}:${Updater.APP_ID}"

    private suspend fun fetch(filter: Filter, relays: List<String>): List<Event> {
        val client = ClientBuilder().build()
        try {
            for (r in relays) runCatching { client.addRelay(RelayUrl.parse(r)) }
            client.connect()
            return client.fetchEvents(filter, Duration.ofSeconds(10)).toVec()
        } finally {
            runCatching { client.shutdown() }
        }
    }

    /** The publisher's Lightning address from its profile (kind 0), signed by the release key. */
    private suspend fun address(): String {
        val events = runCatching {
            fetch(Filter().kind(Kind(0u)).author(PublicKey.parse(Updater.PUBLISHER)), Updater.RELAYS)
        }.getOrDefault(emptyList())
        val profile = events.filter { it.verify() && it.author().toHex() == Updater.PUBLISHER }
            .maxByOrNull { it.createdAt().asSecs() }
        val lud16 = profile?.let { runCatching { JSONObject(it.content()).optString("lud16") }.getOrNull() }
        return lud16?.trim()?.lowercase()?.takeIf { HumanName.parse(it) != null } ?: FALLBACK_ADDRESS
    }

    private suspend fun endpoint(): LnurlPay {
        val name = HumanName.parse(address()) ?: error("no Lightning address")
        return Lnurl.fetchPay(Lnurl.addressUrl(name.user, name.domain), "${name.user}@${name.domain}")
    }

    /** Sats zapped to the app so far, or null when it cannot be counted. */
    suspend fun total(): ZapTotal? = withContext(Dispatchers.IO) {
        runCatching {
            val zapKey = endpoint().nostrPubkey ?: return@runCatching null
            val filter = Filter()
                .kind(Kind(9735u))
                .author(PublicKey.parse(zapKey))
                .customTag(SingleLetterTag.lowercase(Alphabet.A), coordinate)
            val seen = HashSet<String>()
            var msat = 0L
            for (e in fetch(filter, RELAYS)) {
                if (!e.verify() || e.author().toHex() != zapKey) continue
                val json = JSONObject(e.asJson())
                if (coordinate !in Nip82.tags(json, "a")) continue
                val invoice = Nip82.tag(json, "bolt11")?.let { runCatching { Bolt11.decode(it) }.getOrNull() } ?: continue
                val amount = invoice.amountMsat ?: continue
                if (!seen.add(invoice.paymentHash ?: invoice.raw)) continue
                msat += amount
            }
            ZapTotal(msat / 1000, seen.size)
        }.getOrNull()
    }

    /**
     * An invoice for an anonymous zap of `sats` to the app, ready for the confirm screen. Falls
     * back to a plain payment to the address when it does not take zaps.
     */
    suspend fun invoice(sats: Long): PayTarget.Invoice = withContext(Dispatchers.IO) {
        val pay = endpoint()
        val msat = sats * 1000
        if (pay.nostrPubkey == null) {
            return@withContext PayTarget.Invoice(Lnurl.fetchInvoice(pay, msat, "Thanks for Allod"), recipient = pay.identifier)
        }
        val request = EventBuilder(Kind(9734u), "")
            .tags(
                listOf(
                    Tag.parse(listOf("relays") + RELAYS),
                    Tag.parse(listOf("amount", msat.toString())),
                    Tag.parse(listOf("p", Updater.PUBLISHER)),
                    Tag.parse(listOf("a", coordinate)),
                ),
            )
            .signWithKeys(Keys.generate())
            .asJson()
        val invoice = Lnurl.fetchInvoice(pay, msat, null, zapRequest = request)
        // NIP-57: the invoice commits to the zap request, or the receipt would not be valid.
        val want = MessageDigest.getInstance("SHA-256").digest(request.toByteArray(Charsets.UTF_8)).toHex()
        require(invoice.descriptionHash == null || invoice.descriptionHash.equals(want, ignoreCase = true)) {
            "the zap invoice does not commit to the zap request"
        }
        PayTarget.Invoice(invoice, recipient = "Allod (${pay.identifier ?: pay.domain})")
    }
}
