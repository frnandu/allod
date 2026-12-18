package net.allod.wallet

import java.io.File
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CurrencySignsTest {
    private val saved = Locale.getDefault(Locale.Category.FORMAT)

    @After fun restore() {
        Locale.setDefault(Locale.Category.FORMAT, saved)
        Fiat.currency.value = null
        Fiat.asCode.value = false
        CurrencySigns.simCountry = null
    }

    private fun region(tag: String) = Locale.setDefault(Locale.Category.FORMAT, Locale.forLanguageTag(tag))
    private fun plain(s: String) = s.replace('\u00A0', ' ')
    private fun format(amount: Double, code: String, asCode: Boolean = false) = plain(Fiat.format(amount, code, asCode))

    @Test fun everyOfferedCurrencyHasASign() {
        assertEquals(emptyList<String>(), (Fiat.COMMON + Fiat.POPULAR).filter { CurrencySigns.sign(it) == it })
    }

    @Test fun sameTableAsTheWebUi() {
        val web = generateSequence(File("").absoluteFile) { it.parentFile }.map { File(it, "web/src/lib/currency.ts") }.first { it.exists() }
        val table = web.readText().substringAfter("const PATTERNS").substringBefore("\n};")
        val rows = Regex("\\b([A-Z]{3}): \"([^\"]+)\"").findAll(table).associate { it.groupValues[1] to it.groupValues[2] }
        assertTrue(rows.size > 100)
        assertEquals(rows, CurrencySigns.PATTERNS)
    }

    @Test fun signAndCodeGoOnTheCurrencysSide() {
        region("en-US")
        assertEquals("$1,234.50", format(1234.5, "USD"))
        assertEquals("USD 1,234.50", format(1234.5, "USD", asCode = true))
        assertEquals("12.34 zł", format(12.34, "PLN"))
        assertEquals("12.34 PLN", format(12.34, "PLN", asCode = true))
        assertEquals("¥500", format(500.0, "JPY"))
        assertEquals("-$5.00", format(-5.0, "USD"))
        region("pl-PL")
        assertEquals("the digits follow the phone, the side does not", "$12,34", format(12.34, "USD"))
    }

    @Test fun euroFollowsTheRegion() {
        region("en-IE")
        assertEquals("€12.34", format(12.34, "EUR"))
        region("de-DE")
        assertEquals("1.234,50 €", format(1234.5, "EUR"))
        region("nl-NL")
        assertEquals("€ 12,34", format(12.34, "EUR"))
        region("fr-CA")
        assertEquals("12,34 $", format(12.34, "CAD"))
    }

    @Test fun euroFollowsTheCountryBeforeTheLanguage() {
        // English phones in Europe: the language alone would say €12.34.
        region("en-PL")
        assertEquals("12.34 €", format(12.34, "EUR"))
        region("en-NL")
        assertEquals("€ 12,34", format(12.34, "EUR"))
        region("en-GB")
        assertEquals("€12.34", format(12.34, "EUR"))
        CurrencySigns.simCountry = "PL"
        assertEquals("12.34 €", format(12.34, "EUR"))
        assertEquals("12.34 EUR", format(12.34, "EUR", asCode = true))
        assertEquals("only the euro moves", "$12.34", format(12.34, "USD"))
        CurrencySigns.simCountry = "IE"
        assertEquals("€12.34", format(12.34, "EUR"))
        CurrencySigns.simCountry = "US"
        region("de-DE")
        assertEquals("12,34 €", format(12.34, "EUR"))
        region("nl-BE")
        assertEquals("€ 12,34", format(12.34, "EUR"))
        region("fr-BE")
        assertEquals("12,34 €", format(12.34, "EUR"))
    }

    @Test fun amountEntryPutsTheUnitOnTheSameSide() {
        region("en-US")
        assertEquals("$" to "", Fiat.affixes("USD"))
        assertEquals("" to "\u00A0zł", Fiat.affixes("PLN"))
        Fiat.asCode.value = true
        assertEquals("USD\u00A0" to "", Fiat.affixes("USD"))
    }

    @Test fun offerPricesNeverLookLikeAnotherCurrency() {
        region("en-US")
        Fiat.currency.value = "USD"
        assertEquals("$5.00", plain(Fiat.formatMinor(500, "USD")))
        assertEquals("CAD 5.00", plain(Fiat.formatMinor(500, "CAD")))
        assertEquals("€5.00", plain(Fiat.formatMinor(500, "EUR")))
        Fiat.currency.value = "MXN"
        assertEquals("USD 5.00", plain(Fiat.formatMinor(500, "USD")))
        assertEquals("$5.00", plain(Fiat.formatMinor(500, "MXN")))
        Fiat.currency.value = null
        assertFalse(CurrencySigns.ambiguous("USD", null))
        assertTrue(CurrencySigns.ambiguous("JPY", null))
    }
}
