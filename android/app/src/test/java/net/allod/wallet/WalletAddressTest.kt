package net.allod.wallet

import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WalletAddressTest {
    private val uri = "nostr+walletconnect://" + "a".repeat(64) + "?relay=wss%3A%2F%2Fr.example&secret=" + "b".repeat(64) + "&lud16=old%40link.example"
    private fun wallet() = WalletEntry(id = "w", name = "W", uri = uri)

    private val reported = JSONArray(
        """[{"address":"Sats@Pay.Example","lnurl":true,"bip353":true},
            {"address":"tips@pay.example","lnurl":false,"bip353":true},
            {"address":"not an address","lnurl":true,"bip353":false},
            {"address":"none@pay.example","lnurl":false,"bip353":false}]""",
    )

    @Test fun theLinkGivesTheFirstAddress() = assertEquals("old@link.example", wallet().lud16)

    @Test fun theWalletsListReplacesIt() {
        val w = wallet().withReportedAddresses(reported)
        assertEquals(listOf("sats@pay.example", "tips@pay.example"), w.addresses.map { it.address })
        assertEquals("sats@pay.example", w.lud16)
        assertEquals(listOf("sats@pay.example", "₿tips@pay.example"), w.receiveNames.map { it.shown })
    }

    @Test fun anOwnersChoiceStays() {
        val w = wallet().copy(lud16 = "me@else.example", addressEdited = true).withReportedAddresses(reported)
        assertEquals("me@else.example", w.lud16)
        assertEquals("me@else.example", w.receiveNames.first().address)
        assertEquals(3, w.receiveNames.size)
    }

    @Test fun anEmptyListClearsAndNoListKeeps() {
        assertNull(wallet().withReportedAddresses(JSONArray()).lud16)
        assertEquals("old@link.example", wallet().withReportedAddresses(null).lud16)
    }

    @Test fun savedAndLoaded() {
        val w = wallet().withReportedAddresses(reported).copy(addressEdited = true)
        val back = WalletEntry.fromJson(w.toJson())
        assertEquals(w, back)
        assertTrue(back.addressEdited)
        assertFalse(back.addresses.first { it.address == "tips@pay.example" }.lnurl)
    }
}
