package net.allod.wallet

import net.allod.wallet.ui.Tx
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TxTest {
    private val split = "Split from prism@example.com: \"nice work!\""

    private fun tx(json: String) = Tx(JSONObject(json))

    @Test fun commentOfAPaymentToAnAddress() {
        val json = JSONObject()
            .put("type", "incoming")
            .put("description", "Payment to bob@example.com")
            .put("metadata", JSONObject().put("comment", split))
        assertEquals(split, Tx(json).title)
        assertEquals(split, Tx(json).note)
        assertEquals("Payment to bob@example.com", Tx(json).description)
    }

    @Test fun noteOfABolt12Payment() {
        val json = JSONObject()
            .put("type", "incoming")
            .put("description", "bob@example.com")
            .put("details", JSONObject().put("payer_note", split))
        assertEquals(split, Tx(json).title)
        // What was paid for stays the title of a payment we made.
        assertEquals("bob@example.com", Tx(json.put("type", "outgoing")).title)
        assertEquals(split, Tx(json).note)
    }

    @Test fun nothingWritten() {
        assertEquals("coffee", tx("""{"type":"incoming","description":"coffee","metadata":{"a":"b"}}""").title)
        assertEquals("Received", tx("""{"type":"incoming"}""").title)
        assertEquals("Sent", tx("""{"type":"outgoing"}""").title)
        val zap = tx("""{"type":"incoming","description":"tips","details":{"payer_note":"nostr:nipB1:ab"}}""")
        assertNull(zap.note)
        assertEquals("tips", zap.title)
    }
}
