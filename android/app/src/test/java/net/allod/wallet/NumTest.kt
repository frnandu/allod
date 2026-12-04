package net.allod.wallet

import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NumTest {
    private val saved = Locale.getDefault(Locale.Category.FORMAT)

    @After fun restore() = Locale.setDefault(Locale.Category.FORMAT, saved)

    private fun region(tag: String) = Locale.setDefault(Locale.Category.FORMAT, Locale.forLanguageTag(tag))

    @Test fun groupingFollowsTheRegion() {
        region("en-US")
        assertEquals("21,000", Num.integer(21_000))
        region("de-DE")
        assertEquals("21.000", Num.integer(21_000))
        assertEquals("21.000 sats", formatSats(21_000, bip177 = false))
    }

    @Test fun decimalsAreTypedEitherWay() {
        region("pl-PL")
        assertEquals(12.5, Num.parseDecimal("12,5")!!, 0.0)
        assertEquals(12.5, Num.parseDecimal("12.5")!!, 0.0)
        assertEquals("12,5", Num.plain(12.5))
        assertNull(Num.parseDecimal("1.2.3"))
        assertNull(Num.parseDecimal(""))
    }

    @Test fun currencyCodesAreSpaced() {
        region("en-US")
        val pln = Fiat.format(12.34, "PLN")
        // "PLN 12.34" (no-break space), never "PLN12.34".
        assertFalse(pln, Regex("[A-Za-z][0-9]").containsMatchIn(pln))
        assertTrue(pln, pln.contains("12.34"))
        assertEquals("$12.34", Fiat.format(12.34, "USD"))
        region("de-DE")
        assertTrue(Fiat.format(1234.5, "EUR").startsWith("1.234,50"))
    }
}
