package net.allod.wallet.pay

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * Live DNS: runs only with `ALLOD_BIP353_LIVE=1`, as it needs the internet.
 */
class Bip353NetworkTest {
    private val live = System.getenv("ALLOD_BIP353_LIVE") == "1"

    @Test
    fun resolvesSignedRecord() = runBlocking {
        assumeTrue(live)
        val r = Bip353Resolver().resolve(HumanName.parse("₿matt@mattcorallo.com")!!)
        assertTrue(r is Bip353Result.Found)
        val target = PaymentResolver(Bip353Resolver()).resolve("₿matt@mattcorallo.com")
        assertTrue(target is PayTarget.Offer)
        assertTrue(target.dnssec)
        assertEquals("₿matt@mattcorallo.com", target.recipient)
    }

    @Test
    fun missingRecordIsNotFound() = runBlocking {
        assumeTrue(live)
        assertEquals(Bip353Result.NotFound, Bip353Resolver().resolve(HumanName.parse("nobody-here@mattcorallo.com")!!))
    }
}
