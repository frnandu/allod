package net.allod.wallet.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import net.allod.wallet.pay.Bolt11
import net.allod.wallet.pay.Bolt12Offer
import net.allod.wallet.pay.PayTarget

class PayeeRowTest {
    private val invoice = Bolt11.decode(
        "lnbc2500u1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdq5xysxxatsyp3k7enxv4jsxqzpu9qrsgquk0rl77nj30yxdy8j9vdx85fkpmdla2087ne0xh8nhedh8w27kyke0lp53ut353s06fv3qfegext0eh0ymjpf39tuven09sam30g4vgpfna3rh",
    )

    private fun offer(issuer: String?) = Bolt12Offer("lno1", null, null, null, null, issuer, null, listOf("bitcoin"))

    @Test
    fun aBareCodeNamesNobody() {
        assertNull(payeeRow(PayTarget.Invoice(invoice)))
        assertNull(payeeRow(PayTarget.Offer(offer(null))))
        assertEquals("Lightning invoice", kindLabel(PayTarget.Invoice(invoice)))
        assertEquals("BOLT12 offer", kindLabel(PayTarget.Offer(offer(null))))
    }

    @Test
    fun anIssuerIsOnlyWhatTheOfferStates() {
        assertEquals("To (as stated in the offer)" to "Bob's shop", payeeRow(PayTarget.Offer(offer("Bob's shop"))))
        // The name that was looked up says more.
        assertEquals("To" to "₿bob@example.com", payeeRow(PayTarget.Offer(offer("Bob's shop"), recipient = "₿bob@example.com", dnssec = true)))
    }
}
