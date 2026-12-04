package net.allod.wallet.pay

import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import net.allod.wallet.formatSats
import org.json.JSONObject

/** An LNURL-pay endpoint (LUD-06), from a Lightning address (LUD-16) or an `lnurl1…` string. */
data class LnurlPay(
    val callback: String,
    val minSendableMsat: Long,
    val maxSendableMsat: Long,
    val commentAllowed: Int,
    val description: String?,
    val identifier: String?,
    val domain: String,
    /** NIP-57: the key that signs this endpoint's zap receipts, when it accepts zaps. */
    val nostrPubkey: String? = null,
)

object Lnurl {
    /** The HTTPS URL behind a Lightning address. */
    fun addressUrl(user: String, domain: String): String {
        val scheme = if (domain.endsWith(".onion")) "http" else "https"
        return "$scheme://$domain/.well-known/lnurlp/$user"
    }

    /** The URL behind `lnurl1…`, `lnurlp://…` (LUD-17) or `lightning:lnurl1…`. */
    fun urlOf(input: String): String? {
        val s = input.trim().removePrefix("lightning:").removePrefix("LIGHTNING:")
        val lower = s.lowercase()
        return when {
            lower.startsWith("lnurl1") -> runCatching { decodeLnurl(lower) }.getOrNull()
            lower.startsWith("lnurlp://") -> "https://" + s.substring(9)
            else -> null
        }
    }

    suspend fun fetchPay(url: String, identifier: String?): LnurlPay = withContext(Dispatchers.IO) {
        val json = get(url)
        require(json.optString("tag") == "payRequest") {
            if (json.optString("tag").isNotEmpty()) "this LNURL is a ${json.optString("tag")}, not a payment request"
            else "not an LNURL-pay endpoint"
        }
        val host = URL(url).host.lowercase()
        val metadata = runCatching { JSONArray(json.optString("metadata")) }.getOrNull()
        var description: String? = null
        var id = identifier
        if (metadata != null) {
            for (i in 0 until metadata.length()) {
                val entry = metadata.optJSONArray(i) ?: continue
                when (entry.optString(0)) {
                    "text/plain" -> description = cleanText(entry.optString(1), 640)
                    // The server names itself: believe it only for its own domain, or
                    // evil.com could show up as alice@trusted.com.
                    "text/identifier", "text/email" -> if (id == null) {
                        id = entry.optString(1).trim().lowercase()
                            .takeIf { it.substringAfter('@', "") == host && HumanName.parse(it) != null }
                    }
                }
            }
        }
        val callback = json.getString("callback")
        require(URL(callback).protocol == "https" || URL(callback).host.endsWith(".onion")) { "LNURL callback must use https" }
        LnurlPay(
            callback = callback,
            minSendableMsat = json.optLong("minSendable", 1000),
            maxSendableMsat = json.optLong("maxSendable", Long.MAX_VALUE),
            commentAllowed = json.optInt("commentAllowed", 0),
            description = description,
            identifier = id,
            domain = host,
            nostrPubkey = json.optString("nostrPubkey").lowercase()
                .takeIf { json.optBoolean("allowsNostr") && it.matches(Regex("^[0-9a-f]{64}$")) },
        )
    }

    /** Asks the endpoint for an invoice and checks that it is for exactly `amountMsat`. */
    suspend fun fetchInvoice(pay: LnurlPay, amountMsat: Long, comment: String?, zapRequest: String? = null): Bolt11 = withContext(Dispatchers.IO) {
        require(amountMsat in pay.minSendableMsat..pay.maxSendableMsat) {
            "amount must be between ${formatSats(pay.minSendableMsat / 1000)} and ${formatSats(pay.maxSendableMsat / 1000)}"
        }
        val sep = if (pay.callback.contains('?')) '&' else '?'
        var url = "${pay.callback}${sep}amount=$amountMsat"
        if (!comment.isNullOrBlank() && pay.commentAllowed > 0) {
            url += "&comment=" + URLEncoder.encode(comment.take(pay.commentAllowed), "UTF-8")
        }
        // NIP-57: a signed zap request (kind 9734); the server publishes the receipt.
        if (zapRequest != null) url += "&nostr=" + URLEncoder.encode(zapRequest, "UTF-8")
        val pr = get(url).optString("pr")
        require(pr.isNotEmpty()) { "the recipient sent no invoice" }
        val invoice = Bolt11.decode(pr)
        require(invoice.amountMsat == amountMsat) {
            "the recipient's invoice is for ${invoice.amountMsat?.let { formatSats(it / 1000) } ?: "any amount"}, not ${formatSats(amountMsat / 1000)}"
        }
        invoice
    }

    private fun get(url: String): JSONObject {
        val u = URL(url)
        require(u.protocol == "https" || u.host.endsWith(".onion")) { "LNURL must use https" }
        val conn = u.openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 20_000
        conn.setRequestProperty("Accept", "application/json")
        try {
            val body = (if (conn.responseCode in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader()?.use { it.readText() }.orEmpty()
            val json = runCatching { JSONObject(body) }.getOrElse {
                throw IllegalStateException("${u.host} answered HTTP ${conn.responseCode}")
            }
            if (json.optString("status").equals("ERROR", ignoreCase = true)) {
                throw IllegalStateException(json.optString("reason").ifEmpty { "${u.host} refused the request" })
            }
            return json
        } finally {
            conn.disconnect()
        }
    }
}
