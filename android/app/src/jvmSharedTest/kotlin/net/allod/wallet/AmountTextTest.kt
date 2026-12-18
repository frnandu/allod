package net.allod.wallet

import androidx.compose.ui.graphics.Color
import java.util.Locale
import net.allod.wallet.ui.amountText
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The amount as shown while typing, and where the cursor goes in it. */
class AmountTextTest {
    private val saved = Locale.getDefault(Locale.Category.FORMAT)

    @After fun restore() = Locale.setDefault(Locale.Category.FORMAT, saved)

    private fun region(tag: String) = Locale.setDefault(Locale.Category.FORMAT, Locale.forLanguageTag(tag))

    @Test fun unitAndGroupingAreShown() {
        region("en-US")
        assertEquals("21,000 sats", amountText("21000", "", " sats", Color.Gray, 64f).text.text)
        assertEquals("a little room after a symbol", "€\u00A01,234.5", amountText("1234.5", "€", "", Color.Gray, 64f).text.text)
        assertEquals("a code has its space already", "PLN\u00A012", amountText("12", "PLN\u00A0", "", Color.Gray, 64f).text.text)
        assertEquals("0 sats", amountText("", "", " sats", Color.Gray, 64f).text.text)
    }

    @Test fun cursorStaysAmongTheDigits() {
        region("en-US")
        val map = amountText("21000", "", " sats", Color.Gray, 64f).offsetMapping
        assertEquals("at the end, before the unit", 6, map.originalToTransformed(5))
        assertEquals("a tap on the unit goes to the end", 5, map.transformedToOriginal(11))
        assertEquals("around the grouping mark", 2, map.transformedToOriginal(3))
        val empty = amountText("", "€", "", Color.Gray, 64f).offsetMapping
        assertEquals("after the symbol and its room", 2, empty.originalToTransformed(0))
        assertEquals(0, empty.transformedToOriginal(2))
    }

    @Test fun cursorSurvivesTheRoundTripInEveryRegion() {
        for (tag in listOf("en-US", "de-DE", "pl-PL", "de-CH", "hi-IN", "ar-EG")) {
            region(tag)
            for (typed in listOf("", "0", "7", "21000", "1234567", Num.typed("1234567.89", 2))) {
                val shown = amountText(typed, "€", " x", Color.Gray, 64f)
                for (i in 0..typed.length) {
                    val at = shown.offsetMapping.originalToTransformed(i)
                    assertTrue("$tag $typed", at in 1..shown.text.length - 2)
                    assertEquals("$tag $typed at $i", i, shown.offsetMapping.transformedToOriginal(at))
                }
            }
        }
    }
}
