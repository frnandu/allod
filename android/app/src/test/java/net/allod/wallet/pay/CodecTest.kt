package net.allod.wallet.pay

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class CodecTest {
    // BOLT 11 test vector: "Please send $3 for a cup of coffee to the same peer, within one minute".
    private val coffee = "lnbc2500u1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdq5xysxxatsyp3k7enxv4jsxqzpu9qrsgquk0rl77nj30yxdy8j9vdx85fkpmdla2087ne0xh8nhedh8w27kyke0lp53ut353s06fv3qfegext0eh0ymjpf39tuven09sam30g4vgpfna3rh"

    // BOLT 11 test vector: "Please make a donation of any amount using payment_hash 0001020304050607080900010203040506070809000102030405060708090102 to me @03e7156ae33b0a208d0744199163177e909e80176e55d97a2f221ede0f934dd9ad".
    private val donation = "lnbc1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaq9qrsgq357wnc5r2ueh7ck6q93dj32dlqnls087fxdwk8qakdyafkq3yap9us6v52vjjsrvywa6rt52cm9r9zqt8r2t7mlcwspyetp5h2tztugp9lfyql"

    @Test
    fun decodesBolt11() {
        val inv = Bolt11.decode(coffee)
        assertEquals("bitcoin", inv.network)
        assertEquals(250_000_000L, inv.amountMsat)
        assertEquals("1 cup coffee", inv.description)
        assertEquals(60L, inv.expirySecs)
        assertEquals(1496314658L, inv.timestamp)
        assertEquals("0001020304050607080900010203040506070809000102030405060708090102", inv.paymentHash)

        val any = Bolt11.decode(donation.uppercase())
        assertNull(any.amountMsat)
        assertEquals("Please consider supporting this project", any.description)
        assertEquals(3600L, any.expirySecs)
    }

    @Test
    fun rejectsBadChecksum() {
        assertThrows(IllegalArgumentException::class.java) { Bolt11.decode(coffee.dropLast(1) + "q") }
    }

    @Test
    fun decodesOffers() {
        // From the BOLT 12 test vectors (as in rust-lightning): chains, description, issuer id.
        val o = Bolt12Offer.decode("lno1qgsyxjtl6luzd9t3pr62xr7eemp6awnejusgf6gw45q75vcfqqqqqqq2p32x2um5ypmx2cm5dae8x93pqthvwfzadd7jejes8q9lhc4rvjxd022zv5l44g6qah82ru5rdpnpj")
        assertEquals(listOf("testnet"), o.chains)
        assertEquals("Test vectors", o.description)
        assertNull(o.amountMsat)

        // `+` splits, as BOLT 12 allows.
        val split = Bolt12Offer.decode("lno1qgsyxjtl6luzd9t3pr62xr7eemp6awnejusgf6gw45q75vcfqqqqqqq2p32x2um5ypmx2cm5dae8x+ 93pqthvwfzadd7jejes8q9lhc4rvjxd022zv5l44g6qah82ru5rdpnpj")
        assertEquals(o.description, split.description)

        // Amount 0 is invalid.
        assertThrows(IllegalArgumentException::class.java) {
            Bolt12Offer.decode("lno1pqqq5qqkyyp4he0fg7pqje62jmnq78cr0ashv4q06qql58tyd9rhp3t2wuyugtq")
        }
    }

    @Test
    fun parsesBip321() {
        val u = Bip321.parse("bitcoin:BC1QXYZ?amount=0.00021&label=Shop&lightning=lnbc1x&lno=lno1abc&message=Thanks%20a%20lot")
        assertEquals("BC1QXYZ", u.address)
        assertEquals(21_000_000L, u.amountMsat)
        assertEquals("Shop", u.label)
        assertEquals("Thanks a lot", u.message)
        assertEquals("lnbc1x", u.lightning)
        assertEquals("lno1abc", u.offer)

        val onlyOffer = Bip321.parse("BITCOIN:?LNO=lno1abc")
        assertNull(onlyOffer.address)
        assertEquals("lno1abc", onlyOffer.offer)

        assertThrows(IllegalArgumentException::class.java) { Bip321.parse("bitcoin:bc1q?req-pop=1") }
    }

    @Test
    fun parsesHumanNames() {
        assertEquals(HumanName("matt", "mattcorallo.com", true), HumanName.parse("₿Matt@MattCorallo.com"))
        assertEquals(HumanName("alice", "example.org", false), HumanName.parse(" alice@example.org "))
        assertEquals("alice.user._bitcoin-payment.example.org.", HumanName.parse("alice@example.org")!!.dnsName)
        assertNull(HumanName.parse("alice@localhost"))
        assertNull(HumanName.parse("alice@1.2.3.4"))
        assertNull(HumanName.parse("@example.org"))
        assertNull(HumanName.parse("lnbc1abc"))
    }

    @Test
    fun decodesLnurl() {
        // LUD-01 example.
        val s = "LNURL1DP68GURN8GHJ7UM9WFMXJCM99E3K7MF0V9CXJ0M385EKVCENXC6R2C35XVUKXEFCV5MKVV34X5EKZD3EV56NYD3HXQURZEPEXEJXXEPNXSCRVWFNV9NXZCN9XQ6XYEFHVGCXXCMYXYMNSERXFQ5FNS"
        assertEquals(
            "https://service.com/api?q=3fc3645b439ce8e7f2553a69e5267081d96dcd340693afabe04be7b0ccd178df",
            decodeLnurl(s),
        )
        assertTrue(Lnurl.urlOf("lightning:$s")!!.startsWith("https://service.com/"))
        assertEquals("https://x.org/p", Lnurl.urlOf("lnurlp://x.org/p"))
    }

    @Test
    fun cleansUntrustedText() {
        // Bidi override would show "evil.com" as "moc.live"; control characters and newlines go too.
        assertEquals("Allod moc.live", cleanText("Allod \u202Emoc.live\u202C"))
        assertEquals("a b", cleanText("a\n\tb"))
        assertNull(cleanText("  \u200F "))
        assertEquals("abcd…", cleanText("abcdefgh", 5))
    }

    @Test
    fun normalizesNetworks() {
        assertEquals("bitcoin", normalizeNetwork("mainnet"))
        assertEquals(normalizeNetwork(Bolt11.decode(coffee).network), normalizeNetwork("mainnet"))
        assertEquals("testnet", normalizeNetwork("testnet4"))
        assertEquals("signet", normalizeNetwork("signet"))
        assertNull(normalizeNetwork(""))
    }
}
