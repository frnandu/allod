package net.allod.wallet

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Test

class UnitsTest {
    @Test
    fun formatsSatsAndBip177() {
        Locale.setDefault(Locale.US)
        assertEquals("21,000 sats", formatSats(21_000, bip177 = false))
        assertEquals("1 sat", formatSats(1, bip177 = false))
        assertEquals("₿21,000", formatSats(21_000, bip177 = true))
        assertEquals("+₿2,100", formatSats(2_100, "+", bip177 = true))
        assertEquals("−2,100 sats", formatSats(2_100, "−", bip177 = false))
    }
}
