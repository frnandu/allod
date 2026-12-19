package net.allod.wallet

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import org.json.JSONObject

class PaymentFailureTest {
    private val lookup = PaymentLookup("aa", null, 0)

    @Test
    fun onlyAPaymentThatIsOverCountsAsPaid() {
        for (paid in listOf("""{"preimage":"00"}""", """{"state":"settled"}""")) paidOrThrow(JSONObject(paid), lookup)
        assertFailsWith<PaymentOutcomeUnknown> { paidOrThrow(JSONObject("""{"state":"pending"}"""), lookup) }
        val e = assertFailsWith<NwcException> { paidOrThrow(JSONObject("""{"state":"failed","failure_reason":"RouteNotFound"}"""), lookup) }
        assertTrue(paymentFailure(e).what.startsWith("No route"))
    }

    @Test
    fun aPaymentStillUnderWayHasNotFailed() {
        // As Allod says it, which has no code for it.
        assertTrue(NwcException("OTHER", "payment is still pending").saysStillPaying)
        assertTrue(NwcException("OTHER", "a payment for this invoice is already in progress").saysStillPaying)
        assertFalse(NwcException("OTHER", "this invoice has already been paid").saysStillPaying)
        assertFalse(NwcException("PAYMENT_FAILED", "RouteNotFound").saysStillPaying)
    }

    @Test
    fun saysWhyInTheOwnersWordsAndTheWallets() {
        val route = paymentFailure(NwcException("PAYMENT_FAILED", "RouteNotFound"))
        assertTrue(route.certain)
        assertEquals("RouteNotFound", route.said)
        assertTrue(paymentFailure(NwcException("PAYMENT_FAILED", "ROUTE_NOT_FOUND")).what == route.what)
        assertTrue(paymentFailure(NwcException("PAYMENT_FAILED", "RecipientRejected")).what.contains("refused"))
        assertTrue(paymentFailure(NwcException("PAYMENT_FAILED", "InvoiceRequestExpired")).what.contains("offline"))
        // Nothing to add to it.
        assertNull(paymentFailure(NwcException("PAYMENT_FAILED", "payment failed")).said)
        assertNull(paymentFailure("").said)
        assertEquals("This invoice has expired", paymentFailure(IllegalArgumentException("This invoice has expired")).what)
        assertEquals("Payment failed. This invoice has already been paid.", paymentFailure(NwcException("OTHER", "this invoice has already been paid")).toString())
    }

    @Test
    fun doesNotPromiseThatNothingWasPaidWhenTheWalletDoesNotSaySo() {
        for (code in listOf("INTERNAL", "OTHER", "TEMPORARILY_UNAVAILABLE", "RELAY", "SOMETHING_NEW")) {
            val f = paymentFailure(NwcException(code, "oops"))
            assertFalse(f.certain, code)
            assertEquals("Payment not confirmed", f.title)
            assertTrue(f.what.contains("before paying again"), code)
        }
    }
}
