package net.allod.wallet

import java.net.ServerSocket
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import rust.nostr.sdk.Client
import rust.nostr.sdk.ClientBuilder
import rust.nostr.sdk.Event
import rust.nostr.sdk.EventBuilder
import rust.nostr.sdk.Filter
import rust.nostr.sdk.HandleNotification
import rust.nostr.sdk.Keys
import rust.nostr.sdk.Kind
import rust.nostr.sdk.LocalRelay
import rust.nostr.sdk.NostrSigner
import rust.nostr.sdk.RelayBuilder
import rust.nostr.sdk.RelayMessage
import rust.nostr.sdk.RelayUrl
import rust.nostr.sdk.Tag

/** The client against a relay in this process, with the wallet's side played here. */
class NwcNotificationTest {
    private val walletKeys = Keys.generate()
    private val appKeys = Keys.generate()
    private val port = ServerSocket(0).use { it.localPort }
    private val url = "ws://127.0.0.1:$port"

    private suspend fun relay() = LocalRelay(RelayBuilder().addr("127.0.0.1").port(port.toUShort())).also { it.run() }

    private suspend fun connected(keys: Keys): Client =
        ClientBuilder().signer(NostrSigner.keys(keys)).build().also {
            it.addRelay(RelayUrl.parse(url))
            it.connect()
            it.waitForConnection(java.time.Duration.ofSeconds(5))
        }

    private suspend fun event(kind: Int, from: Keys, body: JSONObject, vararg tags: Tag): Event =
        EventBuilder(Kind(kind.toUShort()), NostrSigner.keys(from).nip44Encrypt(appKeys.publicKey(), body.toString()))
            .tags(listOf(Tag.publicKey(appKeys.publicKey())) + tags)
            .signWithKeys(from)

    private fun received(hash: String) = JSONObject()
        .put("notification_type", PAYMENT_RECEIVED)
        .put("notification", JSONObject().put("type", "incoming").put("payment_hash", hash).put("amount", 21_000))

    @Test
    fun notificationsArriveAlsoAfterTheRelayWasAway() = runBlocking {
        var relay = relay()
        val client = NwcClient(NwcUri(walletKeys.publicKey().toHex(), listOf(url), appKeys.secretKey().toHex()))
        val got = Channel<Pair<String, JSONObject>>(Channel.UNLIMITED)
        client.onNotification = { type, payment -> got.trySend(type to payment) }
        client.connect()
        assertTrue(client.online())

        // Someone else's is not the wallet's.
        val stranger = Keys.generate()
        connected(stranger).sendEvent(event(23197, stranger, received("ee")))
        var wallet = connected(walletKeys)
        wallet.sendEvent(event(23197, walletKeys, received("aa11")))
        val (type, payment) = withTimeout(5_000) { got.receive() }
        assertEquals(PAYMENT_RECEIVED, type)
        assertEquals("aa11", payment.getString("payment_hash"))
        assertNull(withTimeoutOrNull(300) { got.receive() })

        relay.shutdown()
        withTimeout(10_000) { while (client.online()) delay(50) }
        relay = relay()
        client.reconnect()
        withTimeout(30_000) { while (!client.online()) delay(50) }
        delay(500)
        wallet = connected(walletKeys)
        wallet.sendEvent(event(23197, walletKeys, received("bb22")))
        assertEquals("bb22", withTimeout(5_000) { got.receive() }.second.getString("payment_hash"))
        client.close()
        relay.shutdown()
    }

    @Test
    fun lookupPaymentNamesTheTypeAndTheKey() = runBlocking {
        val relay = relay()
        val wallet = connected(walletKeys)
        val asked = Channel<JSONObject>(Channel.UNLIMITED)
        val scope = CoroutineScope(Dispatchers.IO)
        wallet.subscribe(Filter().kind(Kind(23194u)).pubkey(walletKeys.publicKey()))
        scope.launch {
            wallet.handleNotifications(object : HandleNotification {
                override suspend fun handle(relayUrl: RelayUrl, subscriptionId: String, event: Event) {
                    asked.send(JSONObject(NostrSigner.keys(walletKeys).nip44Decrypt(appKeys.publicKey(), event.content())))
                    val answer = JSONObject().put("result_type", "lookup_payment").put("result", JSONObject().put("state", "settled"))
                    wallet.sendEvent(event(23195, walletKeys, answer, Tag.event(event.id())))
                }

                override suspend fun handleMsg(relayUrl: RelayUrl, msg: RelayMessage) {}
            })
        }
        val client = NwcClient(NwcUri(walletKeys.publicKey().toHex(), listOf(url), appKeys.secretKey().toHex()))
        client.connect()
        delay(300)
        withTimeout(20_000) {
            assertEquals("settled", client.lookupPayment("aa11", null).getString("state"))
            val byHash = asked.receive()
            assertEquals("lookup_payment", byHash.getString("method"))
            assertEquals("""{"payment_type":"bolt11","lookup":{"payment_hash":"aa11"}}""".let(::JSONObject).toString(), byHash.getJSONObject("params").toString())
            client.lookupPayment(null, "bb22")
            assertEquals("""{"payment_type":"bolt12","lookup":{"offer_id":"bb22"}}""".let(::JSONObject).toString(), asked.receive().getJSONObject("params").toString())
        }
        scope.cancel()
        client.close()
        relay.shutdown()
    }
}
