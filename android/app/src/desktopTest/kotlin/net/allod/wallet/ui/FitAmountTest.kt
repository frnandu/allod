package net.allod.wallet.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import net.allod.wallet.Units

/** A balance that does not fit its width gets smaller; it is never cut off or broken over lines. */
class FitAmountTest {
    /** The style [FitToWidth] picks for `text` in a box `width` dp wide. */
    private fun fitted(text: String, width: Int, fontScale: Float = 1f, after: String = ""): TextStyle {
        var picked: TextStyle? = null
        val scene = ImageComposeScene(1080, 600, Density(3f, fontScale)) {
            AllodTheme {
                Box(Modifier.width(width.dp)) {
                    FitToWidth(heroStyle(text.length), text, after = after, afterStyle = MaterialTheme.typography.titleLarge) { picked = it }
                }
            }
        }
        scene.render()
        scene.close()
        return picked!!
    }

    @Test
    fun aShortAmountKeepsItsSize() {
        assertEquals(64f, fitted("210", 280).fontSize.value)
    }

    @Test
    fun aLongAmountShrinksToFitAndNoFurther() {
        val roomy = fitted("21,000,000", 420).fontSize.value
        val tight = fitted("21,000,000", 220, after = " sats").fontSize.value
        assertTrue(tight < roomy, "$tight < $roomy")
        assertTrue(tight > 20f, "still readable: $tight")
    }

    @Test
    fun largeTextShrinksItToo() {
        assertTrue(fitted("1,234,567", 280, fontScale = 1.3f, after = " sats").fontSize.value < fitted("1,234,567", 280, after = " sats").fontSize.value)
    }

    @Test
    fun noLimitOnTheWidthChangesNothing() {
        val style = TextStyle(fontSize = 40.sp)
        var picked: TextStyle? = null
        val scene = ImageComposeScene(400, 200, Density(1f)) {
            val measurer = rememberTextMeasurer()
            picked = fittedStyle(measurer, style, "21,000,000", Constraints.Infinity)
        }
        scene.render()
        scene.close()
        assertEquals(style, picked)
    }

    /** The whole balance of Home, at a narrow phone's width and with large text: ink never reaches the edge it would be cut at. */
    @Test
    fun theBalanceIsNotCutOffAtTheEdge() {
        Units.bip177.value = false
        for ((sats, scale) in listOf(1_234_567L to 1f, 21_000_000L to 1f, 21_000_000L to 1.3f, 210_000L to 2f)) {
            val boxDp = 280
            val density = Density(2f, scale)
            val scene = ImageComposeScene(360 * 2, 240, density) {
                AllodTheme {
                    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                        // The surface asks its child for the whole screen: the outer box lets the inner one be narrower.
                        Box { Box(Modifier.width(boxDp.dp)) { AmountDisplay(sats, hero = true, second = false) } }
                    }
                }
            }
            val pixels = scene.render().toComposeImageBitmap().toPixelMap()
            scene.close()
            val empty = pixels[pixels.width - 1, 0]
            fun inkIn(x: Int) = (0 until pixels.height).any { y -> pixels[x, y].let { abs(it.red - empty.red) > 0.3f } }
            // Cut off means ink right up to the box's last pixel column.
            assertTrue(!inkIn(boxDp * 2 - 1), "$sats at x$scale touches the right edge")
            // And something was drawn.
            assertTrue((0 until boxDp * 2).any(::inkIn), "$sats at x$scale drew nothing")
        }
    }
}
