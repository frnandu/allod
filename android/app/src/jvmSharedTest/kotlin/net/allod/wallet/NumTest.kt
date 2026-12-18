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

    @Test fun amountsAreCleanedWhileTyped() {
        region("en-US")
        assertEquals("21000", Num.typed("21000", 0))
        assertEquals("no marks in sats", "2150", Num.typed("21.50", 0))
        assertEquals("either mark types the regional one", "12.5", Num.typed("12,5", 2))
        assertEquals("one mark only", "12.55", Num.typed("12.5.5", 2))
        assertEquals("no more decimals than the currency has", "12.50", Num.typed("12.509", 2))
        assertEquals("0.5", Num.typed(".5", 2))
        assertEquals("5", Num.typed("05", 0))
        assertEquals("", Num.typed("abc", 2))
        region("de-DE")
        assertEquals("12,5", Num.typed("12.5", 2))
    }

    @Test fun pastedAmountsKeepTheirValue() {
        for (tag in listOf("en-US", "de-DE", "pl-PL")) {
            region(tag)
            for (p in listOf("1,234.56", "1.234,56", "1 234,56", "€1234.56")) assertEquals("$tag $p", 1234.56, Num.parseDecimal(Num.ungrouped(p, 2))!!, 0.0)
            for (p in listOf("21,000", "21.000", "21 000 sats", "₿21,000", "21000")) {
                assertEquals("$tag $p", "21000", Num.ungrouped(p, 0))
                assertEquals("$tag $p", 21000.0, Num.parseDecimal(Num.ungrouped(p, 2))!!, 0.0)
            }
            assertEquals("1234567", Num.ungrouped("1,234,567", 0))
            assertEquals("a fraction of a sat is dropped, not counted as sats", "21", Num.ungrouped("21.50", 0))
        }
    }

    @Test fun amountsAreGroupedWhileTyped() {
        region("en-US")
        assertEquals("12.60", Num.editable(12.6, 2))
        assertEquals("12", Num.editable(12.0, 2))
        assertEquals("1890", Num.editable(1889.7, 0))
        assertEquals("21,000", Num.grouped("21000"))
        assertEquals("1,234.5", Num.grouped("1234.5"))
        assertEquals("0.", Num.grouped("0."))
        assertEquals("", Num.grouped(""))
        region("de-DE")
        assertEquals("1.234,5", Num.grouped("1234,5"))
    }
}
