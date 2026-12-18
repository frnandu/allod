package net.allod.wallet

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import org.json.JSONObject

class NoticesTest {
    private val since = 1_000L
    private val invoice = PaymentKey(paymentHash = "aa11")
    private val offer = PaymentKey(offerId = "bb22")

    private fun payment(json: String) = JSONObject(json)

    @Test
    fun anythingSettledWhileWaitingArrived() {
        assertTrue(arrived(payment("""{"type":"incoming","state":"settled","settled_at":1000,"amount":5}"""), emptyList(), since))
        // Services that send no state say when it settled.
        assertTrue(arrived(payment("""{"type":"incoming","settled_at":1001}"""), emptyList(), since))
    }

    @Test
    fun anOlderPaymentDeliveredLateDidNot() {
        val late = """{"type":"incoming","state":"settled","settled_at":999,"payment_hash":"cc33"}"""
        assertFalse(arrived(payment(late), listOf(invoice, offer), since))
        // A shortened push message does not say when.
        assertFalse(arrived(payment("""{"type":"incoming","state":"settled","payment_hash":"cc33"}"""), listOf(invoice), since))
    }

    @Test
    fun aCodeMadeHereCountsWhateverTheClocksSay() {
        assertTrue(arrived(payment("""{"type":"incoming","state":"settled","settled_at":10,"payment_hash":"AA11"}"""), listOf(invoice), since))
        assertTrue(arrived(payment("""{"type":"incoming","state":"settled","settled_at":10,"details":{"offer_id":"bb22"}}"""), listOf(offer), since))
        // The kept offer was paid before, too.
        assertFalse(arrived(payment("""{"type":"incoming","state":"settled","settled_at":10,"details":{"offer_id":"bb22"}}"""), listOf(offer.copy(isNew = false)), since))
    }

    @Test
    fun unpaidOrOutgoingDidNotArrive() {
        assertFalse(arrived(payment("""{"type":"incoming","state":"pending","payment_hash":"aa11"}"""), listOf(invoice), since))
        assertFalse(arrived(payment("""{"type":"incoming","payment_hash":"aa11"}"""), listOf(invoice), since))
        assertFalse(arrived(payment("""{"type":"outgoing","state":"settled","settled_at":2000,"payment_hash":"aa11"}"""), listOf(invoice), since))
    }

    @Test
    fun whatAConnectionMayLookUp() {
        fun w(vararg methods: String) = WalletEntry("1", "w", "nostr+walletconnect://x", methods = methods.toList())
        assertTrue(invoice.canLookUp(w("lookup_payment")))
        assertTrue(invoice.canLookUp(w("lookup_invoice")))
        assertTrue(offer.canLookUp(w("lookup_payment")))
        assertFalse(offer.canLookUp(w("lookup_invoice")))
        assertFalse(invoice.canLookUp(w("list_transactions")))
        assertFalse(PaymentKey().canLookUp(w("lookup_payment")))
    }

    @Test
    fun notificationsAreKeptWithTheWallet() {
        val w = WalletEntry("1", "w", "nostr+walletconnect://x", notifications = listOf(PAYMENT_RECEIVED), offer = "lno1", offerId = "bb22")
        val read = WalletEntry.fromJson(JSONObject(w.toJson().toString()))
        assertEquals(w, read)
        assertTrue(read.notifies(PAYMENT_RECEIVED))
        assertFalse(read.notifies(PAYMENT_SENT))
        // Saved by an earlier version: not known yet.
        assertNull(WalletEntry.fromJson(JSONObject("""{"id":"1","name":"w","uri":"nostr+walletconnect://x"}""")).notifications)
    }

    @Test
    fun aTimedOutPaymentIsRecognised() {
        val byHash = PaymentLookup("aa11", null, 0)
        val byOffer = PaymentLookup(null, "lno1x", 0)
        assertTrue(byHash.matches(payment("""{"type":"outgoing","payment_hash":"AA11"}""")))
        assertFalse(byHash.matches(payment("""{"type":"incoming","payment_hash":"aa11"}""")))
        assertTrue(byOffer.matches(payment("""{"type":"outgoing","details":{"offer":"lno1x"}}""")))
        assertFalse(byOffer.matches(payment("""{"type":"outgoing","payment_hash":"aa11"}""")))
    }
}
