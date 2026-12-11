package net.allod.wallet

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class WalletAuthTest {
    private val pk = "b889ff5b1513b641e2a139f661a661364979c5beee91842f8f0ef42ab558e9d4"
    private val state = "0f".repeat(16)

    @Test
    fun parsesTheSpecExample() {
        val r = WalletAuthRequest.parse(
            "nostr+walletauth://$pk?relay=wss%3A%2F%2Frelay.example.com&state=$state" +
                "&name=Example%20App&request_methods=pay_invoice%20get_balance" +
                "&optional_request_methods=make_invoice+get_balance&notification_types=payment_received" +
                "&max_amount=1000000&renewal_period=monthly&expires_at=1900000000&isolated=true" +
                "&return_to=example%3A%2F%2Fdone",
        )
        assertEquals(pk, r.pubkey)
        assertEquals(listOf("wss://relay.example.com"), r.relays)
        assertEquals("Example App", r.shownName)
        assertEquals(listOf("pay_invoice", "get_balance"), r.requestMethods)
        assertEquals(listOf("make_invoice"), r.optionalMethods)
        assertEquals(listOf("payment_received"), r.notificationTypes)
        assertEquals(1_000_000L, r.maxAmountMsat)
        assertEquals("monthly", r.renewalPeriod)
        assertEquals(1_900_000_000L, r.expiresAt)
        assertTrue(r.isolated)
        assertEquals("example://done", r.returnTo)
    }

    @Test
    fun acceptsAWalletSchemeAndNoSlashes() {
        assertTrue(WalletAuthRequest.isLink("nostr+walletauth+allod://$pk"))
        val r = WalletAuthRequest.parse("nostr+walletauth+allod:$pk?relay=wss://r.example&state=$state")
        assertEquals(pk, r.pubkey)
        assertFalse(WalletAuthRequest.isLink("nostr+walletconnect://$pk"))
    }

    @Test
    fun refusesBadRequests() {
        val base = "nostr+walletauth://$pk?relay=wss://r.example"
        for (bad in listOf(
            base, // no state
            "$base&state=abc", // short state
            "$base&state=${state.uppercase()}",
            "nostr+walletauth://$pk?state=$state", // no relay
            "nostr+walletauth://nothex?relay=wss://r.example&state=$state",
            "$base&state=$state&renewal_period=monthly", // renewal without amount
            "$base&state=$state&max_amount=-5",
        )) {
            assertThrows(bad, IllegalArgumentException::class.java) { WalletAuthRequest.parse(bad) }
        }
    }

    @Test
    fun returnLinkAddsTheConnection() {
        assertEquals(
            "app://cb?x=1&relay_url=wss%3A%2F%2Fr&wallet_pubkey=ab&state=$state#f",
            WalletAuthRequest.returnLink("app://cb?x=1#f", "wss://r", "ab", state, null),
        )
        assertEquals(
            "https://a.example/?relay_url=wss%3A%2F%2Fr&wallet_pubkey=ab&state=$state",
            WalletAuthRequest.returnLink("https://a.example/", "wss://r", "ab", state, null),
        )
        assertNull(WalletAuthRequest.returnLink("intent://x#Intent;end", "wss://r", "ab", state, null))
        assertNull(WalletAuthRequest.returnLink("javascript:alert(1)", "wss://r", "ab", state, null))
    }

    @Test
    fun parsesNwc07DeepLinks() {
        val link = "nostrnwc+allod://connect?appname=My%20App&appicon=https%3A%2F%2Fa.example%2Fi.png&callback=myapp%3A%2F%2Fnwc"
        assertTrue(WalletAuthRequest.isLink(link))
        assertTrue(WalletAuthRequest.isLink("nostrnwc://connect?callback=x%3A%2F%2Fy"))
        val r = WalletAuthRequest.parse(link)
        assertTrue(r.deepLink)
        assertNull(r.pubkey)
        assertNull(r.state)
        assertEquals("My App", r.shownName)
        assertEquals("https://a.example/i.png", r.icon)
        assertEquals("myapp://nwc", r.returnTo)
        assertTrue("pay_invoice" in r.optionalMethods)
        assertThrows(IllegalArgumentException::class.java) { WalletAuthRequest.parse("nostrnwc://connect?appname=x") }
        assertThrows(IllegalArgumentException::class.java) { WalletAuthRequest.parse("nostrnwc://connect?callback=javascript%3Aalert(1)") }
    }

    @Test
    fun deepLinkHostIsIgnored() {
        // Yana's link, as it sends it: any host, an unencoded space in appname, callback `yana://`.
        val yana = "nostrnwc://bla?appname=Yana Wallet&appicon=https%3A%2F%2Fyana.do%2Fimages%2Flogo-new.png&callback=yana%3A%2F%2F"
        val r = WalletAuthRequest.parse(yana)
        assertTrue(r.deepLink)
        assertEquals("Yana Wallet", r.shownName)
        assertEquals("https://yana.do/images/logo-new.png", r.icon)
        assertEquals("yana://", r.returnTo)
        // Yana looks for `yana://?value=` on return.
        assertTrue(WalletAuthRequest.callbackLink(r.returnTo!!, "nostr+walletconnect://ab")!!.startsWith("yana://?value="))
        assertTrue(WalletAuthRequest.parse("nostrnwc:?callback=x%3A%2F%2Fy").deepLink)
    }

    @Test
    fun callbackCarriesTheConnectionLink() {
        val nwc = WalletAuthRequest.connectionLink("ab", listOf("wss://r.example"), "cd", "me@a.example")
        assertEquals("nostr+walletconnect://ab?relay=wss%3A%2F%2Fr.example&secret=cd&lud16=me%40a.example", nwc)
        assertEquals(
            "myapp://nwc?value=" + java.net.URLEncoder.encode(nwc, "UTF-8"),
            WalletAuthRequest.callbackLink("myapp://nwc", nwc),
        )
        assertNull(WalletAuthRequest.callbackLink("intent://x#Intent;end", nwc))
    }
}
