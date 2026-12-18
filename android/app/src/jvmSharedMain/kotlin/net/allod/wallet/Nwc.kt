package net.allod.wallet

import java.net.URLDecoder
import java.time.Duration
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import rust.nostr.sdk.Client
import rust.nostr.sdk.ClientBuilder
import rust.nostr.sdk.Event
import rust.nostr.sdk.EventBuilder
import rust.nostr.sdk.Filter
import rust.nostr.sdk.HandleNotification
import rust.nostr.sdk.Keys
import rust.nostr.sdk.Kind
import rust.nostr.sdk.NostrSigner
import rust.nostr.sdk.PublicKey
import rust.nostr.sdk.RelayMessage
import rust.nostr.sdk.RelayStatus
import rust.nostr.sdk.RelayUrl
import rust.nostr.sdk.Tag
import rust.nostr.sdk.Timestamp

/** A parsed `nostr+walletconnect://` URI; `lud16` is the connection's Lightning address, if any. */
data class NwcUri(
    val walletPubkey: String,
    val relays: List<String>,
    val secret: String,
    val lud16: String? = null,
) {
    companion object {
        fun parse(raw: String): NwcUri {
            val s = raw.trim()
            val rest = when {
                s.startsWith("nostr+walletconnect://") -> s.removePrefix("nostr+walletconnect://")
                s.startsWith("nostrwalletconnect://") -> s.removePrefix("nostrwalletconnect://")
                else -> throw IllegalArgumentException("not a nostr+walletconnect:// link")
            }
            val pubkey = rest.substringBefore('?').trimEnd('/')
            val params = rest.substringAfter('?', "").split('&').filter { it.contains('=') }.map {
                URLDecoder.decode(it.substringBefore('='), "UTF-8") to
                    URLDecoder.decode(it.substringAfter('='), "UTF-8")
            }
            val relays = params.filter { it.first == "relay" }.map { it.second }
            val secret = params.firstOrNull { it.first == "secret" }?.second
                ?: throw IllegalArgumentException("the link has no secret")
            require(pubkey.length == 64) { "the link has no wallet pubkey" }
            require(relays.isNotEmpty()) { "the link has no relay" }
            val lud16 = params.firstOrNull { it.first == "lud16" }?.second?.takeIf { it.contains('@') }
            return NwcUri(pubkey, relays, secret, lud16)
        }
    }
}

enum class RelayState { ONLINE, CONNECTING, OFFLINE }

/** A connection's spending budget (NIP-47 `get_budget`), amounts in msat. */
data class Budget(val usedMsat: Long, val totalMsat: Long, val renewsAt: Long?, val period: String) {
    val leftSats get() = ((totalMsat - usedMsat).coerceAtLeast(0)) / 1000
    val totalSats get() = totalMsat / 1000
    val usedSats get() = usedMsat / 1000
}

/** An error the wallet service returned (NIP-47 `error`), or `RELAY` / `TIMEOUT` from this client. */
class NwcException(val code: String, message: String) : Exception("$code: $message") {
    /** No answer in time: the request may still have been carried out. */
    val outcomeUnknown get() = code == "TIMEOUT" || message.orEmpty().contains("timed out")
}

/**
 * Minimal NIP-47 client: NIP-44 encrypted requests (kind 23194), responses (kind 23195) and
 * notifications (kind 23197) over the link's relays.
 */
class NwcClient(val uri: NwcUri) {
    /** Told of every notification: its type and the payment. */
    @Volatile
    var onNotification: (String, JSONObject) -> Unit = { _, _ -> }

    companion object {
        private val RESPONSE = 23195.toUShort()
        private val NOTIFICATION = 23197.toUShort()

        /** Payments can take a while to find a route: wait longer than for other requests. */
        const val PAY_TIMEOUT_MS = 150_000L

        /** Seconds a request stays valid after the app stops waiting for its answer. */
        const val EXPIRY_MARGIN_SECS = 30uL

        /** How long to wait for the first relay of a link to connect. */
        val CONNECT_TIMEOUT: Duration = Duration.ofSeconds(15)
    }

    private val keys = Keys.parse(uri.secret)
    private val signer = NostrSigner.keys(keys)
    private val wallet = PublicKey.parse(uri.walletPubkey)
    private val client: Client = ClientBuilder().signer(signer).build()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val pending = ConcurrentHashMap<String, CompletableDeferred<JSONObject>>()
    private var listener: Job? = null

    suspend fun connect() {
        for (r in uri.relays) client.addRelay(RelayUrl.parse(r))
        // connect() only starts connecting: wait, so the first request is not dropped. One
        // relay is enough; the others keep connecting and get the subscription when they do.
        client.connect()
        waitForAnyRelay()
        // Responses and notifications are ephemeral: subscribe before sending any request. Allow for a
        // phone clock that runs ahead of the wallet's.
        val since = Timestamp.fromSecs((Timestamp.now().asSecs() - 120u).coerceAtLeast(0u))
        client.subscribe(
            Filter()
                .kinds(listOf(Kind(RESPONSE), Kind(NOTIFICATION)))
                .author(wallet)
                .pubkey(keys.publicKey())
                .since(since),
        )
        listener = scope.launch {
            client.handleNotifications(object : HandleNotification {
                override suspend fun handle(relayUrl: RelayUrl, subscriptionId: String, event: Event) {
                    when (event.kind().asU16()) {
                        RESPONSE -> onResponse(event)
                        NOTIFICATION -> onNotice(event)
                    }
                }

                override suspend fun handleMsg(relayUrl: RelayUrl, msg: RelayMessage) {}
            })
        }
    }

    private suspend fun onResponse(event: Event) {
        val requestId = event.tags().eventIds().firstOrNull()?.toHex() ?: return
        val waiter = pending[requestId] ?: return
        runCatching { JSONObject(signer.nip44Decrypt(wallet, event.content())) }
            .onSuccess { waiter.complete(it) }
    }

    private suspend fun onNotice(event: Event) {
        // Only the wallet can have encrypted it to this connection.
        val body = runCatching { JSONObject(signer.nip44Decrypt(wallet, event.content())) }.getOrNull() ?: return
        onNotification(body.optString("notification_type"), body.optJSONObject("notification") ?: return)
    }

    /** Whether notifications can arrive now: one relay of the link is connected. */
    suspend fun online(): Boolean = uri.relays.any { r ->
        runCatching { client.relay(RelayUrl.parse(r)).isConnected() }.getOrDefault(false)
    }

    /** Sends one request and waits for its response; throws [NwcException] on an error. */
    suspend fun request(method: String, params: JSONObject = JSONObject(), timeoutMs: Long = 60_000): JSONObject {
        val body = JSONObject().put("method", method).put("params", params).toString()
        val content = signer.nip44Encrypt(wallet, body)
        // NIP-40: a request that reaches the wallet only after this app stopped waiting is
        // dropped, so a payment cannot go through behind the user's back (and be paid
        // twice when they try again). The margin allows for clocks a little apart.
        val expiration = Timestamp.fromSecs(Timestamp.now().asSecs() + (timeoutMs / 1000).toULong() + EXPIRY_MARGIN_SECS)
        val event = EventBuilder(Kind(23194u), content)
            .tags(
                listOf(
                    Tag.publicKey(wallet),
                    Tag.parse(listOf("encryption", "nip44_v2")),
                    Tag.expiration(expiration),
                ),
            )
            .signWithKeys(keys)
        val id = event.id().toHex()
        val waiter = CompletableDeferred<JSONObject>()
        pending[id] = waiter
        try {
            var sent = sendFirstOk(event)
            if (sent.accepted == null) {
                // Android closes sockets of background apps: reconnect once and retry.
                client.connect()
                waitForAnyRelay()
                sent = sendFirstOk(event)
            }
            val relay = sent.accepted
                ?: throw NwcException(
                    "RELAY",
                    "no relay accepted the request (${sent.failed.entries.joinToString { "${it.key}: ${it.value}" }})",
                )
            val response = try {
                withTimeout(timeoutMs) { waiter.await() }
            } catch (e: kotlinx.coroutines.TimeoutCancellationException) {
                throw NwcException("TIMEOUT", "no answer from the wallet in ${timeoutMs / 1000} s (request sent to $relay)")
            }
            response.optJSONObject("error")?.let {
                throw NwcException(it.optString("code"), it.optString("message"))
            }
            return response.optJSONObject("result") ?: JSONObject()
        } finally {
            pending.remove(id)
        }
    }

    /** Waits until one relay of the link is connected, at most [timeout]. */
    private suspend fun waitForAnyRelay(timeout: Duration = CONNECT_TIMEOUT) {
        val deadline = System.nanoTime() + timeout.toNanos()
        while (System.nanoTime() < deadline) {
            if (online()) return
            delay(100)
        }
    }

    /** The relay that accepted an event first, or why each relay refused it. */
    private class SendResult(val accepted: String?, val failed: Map<String, String>)

    /**
     * Sends [event] to every relay of the link at once and returns when the first one
     * accepts it. Sending to all together would wait for each relay's `OK`, so one relay
     * that is down held every request for rust-nostr's whole `OK` timeout (10 s). The
     * other sends finish in the background.
     */
    private suspend fun sendFirstOk(event: Event): SendResult {
        val relays = uri.relays.distinct()
        val results = Channel<Pair<String, String?>>(relays.size)
        for (r in relays) {
            scope.launch {
                val error = try {
                    val out = client.sendEventTo(listOf(RelayUrl.parse(r)), event)
                    if (out.success.isNotEmpty()) null else out.failed.values.firstOrNull() ?: "refused"
                } catch (e: Exception) {
                    e.message ?: e.toString()
                }
                results.send(r to error)
            }
        }
        val failed = LinkedHashMap<String, String>()
        repeat(relays.size) {
            val (relay, error) = results.receive()
            if (error == null) return SendResult(relay, failed)
            failed[relay] = error
        }
        return SendResult(null, failed)
    }

    suspend fun getInfo() = request("get_info")

    /** NIP-47 `get_budget`: null when the connection has no budget (an empty result). */
    suspend fun getBudget(): Budget? {
        val r = request("get_budget")
        if (!r.has("total_budget")) return null
        return Budget(
            usedMsat = r.optLong("used_budget"),
            totalMsat = r.optLong("total_budget"),
            renewsAt = r.optLong("renews_at").takeIf { r.has("renews_at") && it > 0 },
            period = r.optString("renewal_period").ifEmpty { "never" },
        )
    }

    /** Balance in sats. */
    suspend fun getBalanceSats(): Long = request("get_balance").optLong("balance") / 1000

    /** Pays a BOLT11 invoice; `amountMsat` only for an invoice without an amount. */
    suspend fun payInvoice(invoice: String, amountMsat: Long? = null): JSONObject =
        request(
            "pay_invoice",
            JSONObject().put("invoice", invoice).apply { amountMsat?.let { put("amount", it) } },
            PAY_TIMEOUT_MS,
        )

    /**
     * Pays a BOLT12 offer (or a `bitcoin:` URI with `lno=`) with NIP-47 `pay`; falls back to
     * `pay_offer` for wallets that only offer that method.
     */
    suspend fun payOffer(offer: String, amountMsat: Long?, payerNote: String?, method: String = "pay"): JSONObject {
        val params = JSONObject()
        if (method == "pay_offer") params.put("offer", offer) else params.put("payment", offer)
        amountMsat?.let { params.put("amount", it) }
        payerNote?.takeIf { it.isNotBlank() }?.let { params.put("payer_note", it) }
        return request(method, params, PAY_TIMEOUT_MS)
    }

    /** Creates a BOLT11 invoice; returns the `make_invoice` result (`invoice`, `payment_hash`, ...). */
    suspend fun makeInvoice(sats: Long?, description: String): JSONObject =
        request(
            "make_invoice",
            JSONObject().put("description", description).apply { sats?.let { put("amount", it * 1000) } },
        )

    /** Creates a reusable BOLT12 offer; returns the `make_offer` result (`offer`, `offer_id`, ...). */
    suspend fun makeOffer(sats: Long?, description: String): JSONObject =
        request(
            "make_offer",
            JSONObject().put("description", description).apply { sats?.let { put("amount", it * 1000) } },
        )

    suspend fun lookupInvoice(paymentHash: String): JSONObject =
        request("lookup_invoice", JSONObject().put("payment_hash", paymentHash))

    /** NWC-09 `lookup_payment`, by an invoice's payment hash or by the id of the offer that was paid. */
    suspend fun lookupPayment(paymentHash: String?, offerId: String?): JSONObject {
        val lookup = JSONObject()
        if (paymentHash != null) lookup.put("payment_hash", paymentHash) else lookup.put("offer_id", requireNotNull(offerId))
        return request(
            "lookup_payment",
            JSONObject().put("payment_type", if (paymentHash != null) "bolt11" else "bolt12").put("lookup", lookup),
        )
    }

    /** One page of transactions, newest first. */
    suspend fun listTransactions(limit: Int, offset: Int, from: Long? = null, type: String? = null): JSONObject =
        request(
            "list_transactions",
            JSONObject().put("limit", limit).put("offset", offset).apply {
                from?.let { put("from", it) }
                type?.let { put("type", it) }
            },
        )

    /** Registers a Web Push / UnifiedPush endpoint (proposed NWC push extension). */
    suspend fun registerPush(endpoint: String, p256dh: String, auth: String, deviceName: String): JSONObject =
        request(
            "register_push",
            JSONObject()
                .put("endpoint", endpoint)
                .put("p256dh", p256dh)
                .put("auth", auth)
                .put("device_name", deviceName),
        )

    suspend fun unregisterPush(endpoint: String) {
        request("unregister_push", JSONObject().put("endpoint", endpoint))
    }

    /**
     * NIP-47 `create_connection` for an app's request (NWC-08, or NWC-07 with a key Allod made: [pubkey]), with
     * the methods the user approved. `state` and `relays` are passed on so the wallet
     * service (Allod) puts the `state` in its info event and sends it to the app's relays;
     * services that do not know them ignore them. The app's icon goes in `metadata.icon`
     * (unless the app's own metadata already has one), where Allod reads it for its
     * connection list and other services keep it as plain metadata. Returns
     * `wallet_pubkey` (and, from Allod, `relays`).
     */
    suspend fun createConnection(req: WalletAuthRequest, pubkey: String, methods: List<String>): JSONObject {
        val params = JSONObject()
            .put("pubkey", pubkey)
            .put("name", req.shownName)
            .put("request_methods", org.json.JSONArray(methods))
        // NWC-08 only: NWC-07 apps get the whole link back and need no announcement.
        req.state?.let { params.put("state", it).put("relays", org.json.JSONArray(req.relays)) }
        if (req.notificationTypes.isNotEmpty()) params.put("notification_types", org.json.JSONArray(req.notificationTypes))
        req.maxAmountMsat?.let { params.put("max_amount", it) }
        req.renewalPeriod?.let { params.put("budget_renewal", it) }
        req.expiresAt?.let { params.put("expires_at", it) }
        if (req.isolated) params.put("isolated", true)
        val metadata = req.metadata?.let { JSONObject(it.toString()) } ?: JSONObject()
        if (req.icon != null && !metadata.has("icon")) metadata.put("icon", req.icon)
        if (metadata.length() > 0) params.put("metadata", metadata)
        return request("create_connection", params)
    }

    /** Each relay of the link (as written there) with its current connection state. */
    suspend fun relayStatuses(): List<Pair<String, RelayState>> = uri.relays.map { r ->
        val status = runCatching { client.relay(RelayUrl.parse(r)).status() }.getOrNull()
        r to when (status) {
            RelayStatus.CONNECTED -> RelayState.ONLINE
            RelayStatus.INITIALIZED, RelayStatus.PENDING, RelayStatus.CONNECTING, null -> RelayState.CONNECTING
            else -> RelayState.OFFLINE
        }
    }

    /** Connects again to relays that dropped (Android closes sockets of background apps). */
    suspend fun reconnect() {
        client.connect()
    }

    suspend fun close() {
        listener?.cancel()
        client.shutdown()
    }
}
