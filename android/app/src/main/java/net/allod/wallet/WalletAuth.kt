package net.allod.wallet

import java.net.URLDecoder
import java.net.URLEncoder
import org.json.JSONObject

/**
 * An app's request for a wallet connection, in one of two forms:
 *
 * - NWC-08 (Nostr flow): `nostr+walletauth://<client pubkey>?relay=…&state=…&request_methods=…`,
 *   also with a wallet's name in the scheme (`nostr+walletauth+allod://`). The app keeps its
 *   secret; the wallet service announces the new connection with a kind 13194 event that
 *   names the app and repeats [state], sent to [relays].
 * - NWC-07 (deep link): `nostrnwc://connect?appname=…&appicon=…&callback=…`, also
 *   `nostrnwc+allod://connect`. Allod makes the connection's key itself ([pubkey] and
 *   [state] are null) and opens [returnTo] with the whole connection link in `value`.
 */
data class WalletAuthRequest(
    /** The app's key (NWC-08); null when Allod makes the key (NWC-07). */
    val pubkey: String?,
    val relays: List<String>,
    val state: String?,
    val name: String? = null,
    val icon: String? = null,
    val returnTo: String? = null,
    val expiresAt: Long? = null,
    /** Millisatoshis per [renewalPeriod]; must be enforced, or the request declined. */
    val maxAmountMsat: Long? = null,
    val renewalPeriod: String? = null,
    val requestMethods: List<String> = emptyList(),
    val optionalMethods: List<String> = emptyList(),
    val notificationTypes: List<String> = emptyList(),
    val isolated: Boolean = false,
    val metadata: JSONObject? = null,
) {
    /** NWC-07: Allod makes the key and hands the app the whole connection link. */
    val deepLink get() = pubkey == null

    /** The name to show: the app's own, which nobody vouches for. */
    val shownName get() = name?.trim()?.take(60)?.ifEmpty { null } ?: "An app"

    companion object {
        private val HEX64 = Regex("^[0-9a-f]{64}$")
        private val STATE = Regex("^[0-9a-f]{32,128}$")
        val RENEWALS = setOf("never", "daily", "weekly", "monthly", "yearly")

        /**
         * What NWC-07 apps get without asking for anything: everything but spending on
         * by default, spending as an option the user can switch off.
         */
        val DEEP_LINK_METHODS = listOf("get_info", "get_balance", "get_budget", "make_invoice", "lookup_invoice", "list_transactions")
        val DEEP_LINK_OPTIONAL = listOf("pay_invoice")

        private fun scheme(raw: String) = raw.trim().substringBefore(':', "").lowercase()

        private fun isWalletAuth(scheme: String) = scheme == "nostr+walletauth" || scheme.startsWith("nostr+walletauth+")

        private fun isDeepLink(scheme: String) = scheme == "nostrnwc" || scheme.startsWith("nostrnwc+")

        /**
         * True for `nostr+walletauth:` / `nostr+walletauth+<wallet>:` (NWC-08) and
         * `nostrnwc:` / `nostrnwc+<wallet>:` (NWC-07) links.
         */
        fun isLink(raw: String): Boolean = scheme(raw).let { isWalletAuth(it) || isDeepLink(it) }

        private fun params(query: String) = query.split('&').filter { it.isNotEmpty() }.map {
            decode(it.substringBefore('=')) to decode(it.substringAfter('=', ""))
        }

        fun parse(raw: String): WalletAuthRequest {
            val s = raw.trim()
            require(isLink(s)) { "not a nostr+walletauth:// or nostrnwc:// link" }
            if (isDeepLink(scheme(s))) return parseDeepLink(s)
            val rest = s.substringAfter(':').removePrefix("//")
            val pubkey = rest.substringBefore('?').trimEnd('/').lowercase()
            require(HEX64.matches(pubkey)) { "the link has no app key" }
            val params = params(rest.substringAfter('?', ""))
            fun one(key: String) = params.firstOrNull { it.first == key }?.second?.trim()?.ifEmpty { null }
            fun list(key: String) = params.filter { it.first == key }
                .flatMap { it.second.split(' ', '+') }.map { it.trim() }.filter { it.isNotEmpty() }.distinct()

            val relays = params.filter { it.first == "relay" }.map { it.second.trim() }
                .filter { it.startsWith("wss://") || it.startsWith("ws://") }.distinct()
            require(relays.isNotEmpty()) { "the link has no relay" }
            require(relays.size <= 10) { "the link names too many relays" }
            val state = one("state") ?: throw IllegalArgumentException("the link has no state")
            require(STATE.matches(state)) { "the link's state is not 32 to 128 lowercase hex characters" }
            val max = one("max_amount")?.let {
                it.toLongOrNull()?.takeIf { n -> n > 0 } ?: throw IllegalArgumentException("max_amount is not a positive number")
            }
            val renewal = one("renewal_period")?.lowercase()
            if (renewal != null) {
                require(renewal in RENEWALS) { "unknown renewal_period $renewal" }
                require(max != null) { "renewal_period needs max_amount" }
            }
            val expires = one("expires_at")?.let {
                it.toLongOrNull() ?: throw IllegalArgumentException("expires_at is not a number")
            }
            val required = list("request_methods")
            return WalletAuthRequest(
                pubkey = pubkey,
                relays = relays,
                state = state,
                name = one("name"),
                icon = one("icon")?.takeIf { it.startsWith("https://") },
                returnTo = one("return_to"),
                expiresAt = expires,
                maxAmountMsat = max,
                renewalPeriod = renewal,
                requestMethods = required,
                optionalMethods = list("optional_request_methods").filter { it !in required },
                notificationTypes = list("notification_types"),
                isolated = one("isolated")?.lowercase() == "true",
                metadata = one("metadata")?.let { runCatching { JSONObject(it) }.getOrNull() },
            )
        }

        /**
         * NWC-07: `nostrnwc://connect?appname=…&appicon=…&callback=…`. The host is not
         * checked: apps send others (Yana sends `nostrnwc://bla?…`) and wallets such as
         * Alby Go accept them, since the scheme alone says what the link asks for.
         */
        private fun parseDeepLink(s: String): WalletAuthRequest {
            val rest = s.substringAfter(':').removePrefix("//")
            val params = params(rest.substringAfter('?', ""))
            fun one(key: String) = params.firstOrNull { it.first == key }?.second?.trim()?.ifEmpty { null }
            val callback = one("callback") ?: throw IllegalArgumentException("the link has no callback")
            require(callbackLink(callback, "x") != null) { "the link's callback cannot be opened" }
            return WalletAuthRequest(
                pubkey = null,
                relays = emptyList(),
                state = null,
                name = one("appname"),
                icon = one("appicon")?.takeIf { it.startsWith("https://") },
                returnTo = callback,
                requestMethods = DEEP_LINK_METHODS,
                optionalMethods = DEEP_LINK_OPTIONAL,
            )
        }

        private fun openable(link: String): Boolean {
            val scheme = link.substringBefore(':', "").lowercase()
            return scheme.isNotEmpty() && scheme !in setOf("intent", "file", "content", "javascript", "data")
        }

        private fun enc(v: String) = URLEncoder.encode(v, "UTF-8")

        private fun withParams(link: String, extra: String): String {
            val fragment = link.substringAfter('#', "")
            val base = link.substringBefore('#')
            val sep = if (!base.contains('?')) "?" else if (base.endsWith('?') || base.endsWith('&')) "" else "&"
            return base + sep + extra + if (fragment.isNotEmpty()) "#$fragment" else ""
        }

        /** NWC-07: the app's callback with the connection link in `value`; null if it must not be opened. */
        fun callbackLink(callback: String, nwcUri: String): String? =
            if (!openable(callback)) null else withParams(callback, "value=" + enc(nwcUri))

        /** A `nostr+walletconnect://` link for a key Allod made (NWC-07). */
        fun connectionLink(walletPubkey: String, relays: List<String>, secret: String, lud16: String?): String =
            "nostr+walletconnect://$walletPubkey?" +
                (relays.map { "relay=" + enc(it) } + "secret=$secret" + listOfNotNull(lud16?.let { "lud16=" + enc(it) }))
                    .joinToString("&")

        // `+` stays a separator in method lists (URLDecoder would make it a space anyway).
        private fun decode(s: String) = runCatching { URLDecoder.decode(s, "UTF-8") }.getOrDefault(s)

        /**
         * The app's `return_to` with the new connection added (`relay_url`, `wallet_pubkey`,
         * `state`, as in NWC-08's HTTP flow); null for links that must not be opened.
         */
        fun returnLink(returnTo: String, relayUrl: String, walletPubkey: String, state: String, lud16: String?): String? {
            if (!openable(returnTo)) return null
            val extra = buildString {
                append("relay_url=").append(enc(relayUrl))
                append("&wallet_pubkey=").append(enc(walletPubkey))
                append("&state=").append(enc(state))
                lud16?.let { append("&lud16=").append(enc(it)) }
            }
            return withParams(returnTo, extra)
        }

        /** How a NIP-47 method reads on the confirmation screen. */
        fun describe(method: String): String = when (method) {
            "get_info" -> "Read the wallet's info"
            "get_balance" -> "Read the balance"
            "get_budget" -> "Read its budget"
            "pay_invoice", "multi_pay_invoice" -> "Pay invoices"
            "pay", "pay_offer", "multi_pay_offer" -> "Pay offers and addresses"
            "pay_keysend", "multi_pay_keysend" -> "Send keysend payments"
            "make_invoice" -> "Create invoices"
            "make_offer" -> "Create offers"
            "make_hold_invoice", "settle_hold_invoice", "cancel_hold_invoice" -> "Hold invoices ($method)"
            "receive" -> "Receive payments"
            "lookup_invoice", "lookup_payment" -> "Look up payments"
            "list_transactions" -> "Read the transaction history"
            "sign_message" -> "Sign messages with the node key"
            "register_push", "unregister_push" -> "Send push notifications"
            else -> method
        }

        fun spends(method: String) = method.startsWith("pay") || method.startsWith("multi_pay")
    }
}
