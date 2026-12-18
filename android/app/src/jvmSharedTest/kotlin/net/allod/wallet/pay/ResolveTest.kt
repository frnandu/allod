package net.allod.wallet.pay

import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Names that have a BIP-353 record, an LNURL endpoint, or both. */
class ResolveTest {
    private val offer = "lno1qgsyxjtl6luzd9t3pr62xr7eemp6awnejusgf6gw45q75vcfqqqqqqq2p32x2um5ypmx2cm5dae8x93pqthvwfzadd7jejes8q9lhc4rvjxd022zv5l44g6qah82ru5rdpnpj"
    private val asked = mutableListOf<String>()

    private fun resolver(record: String?, lnurl: Boolean) = PaymentResolver(
        bip353 = { name -> record?.let { Bip353Result.Found(name, it) } ?: Bip353Result.NotFound },
        lnurl = { name ->
            asked += name.address
            if (!lnurl) throw IllegalStateException("${name.domain} answered HTTP 404")
            LnurlPay("https://${name.domain}/cb", 1_000, 1_000_000, 0, null, name.address, name.domain)
        },
    )

    @Test
    fun addressWithBothUsesTheRecordAndOffersLnurl() = runTest {
        val r = resolver("bitcoin:?lno=$offer", lnurl = true)
        val target = r.resolve("lightning:alice@example.com")
        assertTrue(target is PayTarget.Offer)
        assertTrue(target.dnssec)
        assertEquals("₿alice@example.com", target.recipient)
        assertEquals("the record is used without waiting for LNURL", emptyList<String>(), asked)

        val other = r.lnurlOf(target)!!
        assertEquals("alice@example.com", other.recipient)
        assertEquals(false, other.dnssec)
    }

    @Test
    fun addressWithOnlyARecordHasNoLnurlSide() = runTest {
        val r = resolver("bitcoin:?lno=$offer", lnurl = false)
        assertNull(r.lnurlOf(r.resolve("alice@example.com")))
    }

    @Test
    fun explicitBip353NameNeverAsksLnurl() = runTest {
        val r = resolver("bitcoin:?lno=$offer", lnurl = true)
        assertNull(r.lnurlOf(r.resolve("₿alice@example.com")))
        assertNull(r.lnurlOf(r.resolve(offer)))
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun addressWithoutARecordIsPaidWithLnurlOnly() = runTest {
        val r = resolver(record = null, lnurl = true)
        val target = r.resolve("alice@example.com")
        assertTrue(target is PayTarget.LnurlTarget)
        assertNull("nothing to switch to", r.lnurlOf(target))
        assertEquals(listOf("alice@example.com"), asked)
    }
}
