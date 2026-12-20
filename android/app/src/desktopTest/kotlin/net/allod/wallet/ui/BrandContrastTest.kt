package net.allod.wallet.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import kotlin.test.Test
import kotlin.test.assertTrue

/** White text on the button gradient (and the error text on its box) must be readable: 4.5:1. */
class BrandContrastTest {
    private fun contrast(a: Color, b: Color): Float {
        val (hi, lo) = listOf(a.luminance(), b.luminance()).sortedDescending()
        return (hi + 0.05f) / (lo + 0.05f)
    }

    @Test
    fun whiteTextReadsOnBothEndsOfTheGradient() {
        for ((name, ends) in listOf("light" to GradientLight, "dark" to GradientDark)) {
            for (end in ends) assertTrue(contrast(Color.White, end) >= 4.5f, "$name $end: ${contrast(Color.White, end)}")
        }
    }
}
