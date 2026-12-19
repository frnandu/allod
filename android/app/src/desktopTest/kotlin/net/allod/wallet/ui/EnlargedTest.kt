package net.allod.wallet.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class EnlargedTest {
    private fun size(sats: Long, scale: Float): IntSize {
        var size = IntSize.Zero
        val scene = ImageComposeScene(720, 600, Density(2f)) {
            AllodTheme { Box { Box(Modifier.onSizeChanged { size = it }) { Enlarged(scale, sats, null) } } }
        }
        scene.render()
        scene.close()
        return size
    }

    @Test
    fun aLongAmountStaysOnTheScreen() {
        assertEquals(1.5f, size(210, 1.5f).width / size(210, 1f).width.toFloat(), 0.05f)
        // As wide as it can be, and no wider.
        assertTrue(size(2_100_000_000, 1.5f).width in 650..720)
    }

    /** The first and last row of the amount's digits (no comma, nothing else in those columns). */
    private fun digits(height: Int, content: @Composable () -> Unit): IntRange {
        val scene = ImageComposeScene(1080, height, Density(3f)) {
            AllodTheme { Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background, content = content) }
        }
        val pixels = scene.render().toComposeImageBitmap().toPixelMap()
        scene.close()
        val empty = pixels[0, 0]
        val rows = (height / 3 until height * 2 / 3).filter { y ->
            (0 until 1080).any { x -> pixels[x, y].let { abs(it.red - empty.red) > 0.4f } }
        }
        return rows.first()..rows.last()
    }

    @Test
    fun theDigitsAreInTheMiddleOfTheScreen() {
        for (fiat in listOf(null, "888")) for (extras in listOf(false, true)) for (height in listOf(1080, 2100, 2340)) {
            val (top, low) = if (extras) 52.dp to 16.dp else 0.dp to 0.dp
            val rows = digits(height) {
                Box(Modifier.padding(top = top, bottom = low)) {
                    AmountInTheMiddle(
                        bars = WindowInsets(top = top, bottom = low),
                        // Whatever is around it does not move it.
                        above = { if (extras) Box(Modifier.height(180.dp)) },
                        below = { if (extras) Box(Modifier.height(60.dp)) },
                        bottom = { Text("", Modifier.height(if (extras) 52.dp else 20.dp)) },
                    ) { Enlarged(1.5f, 888, fiat) }
                }
            }
            assertEquals(height / 2f, (rows.first + rows.last + 1) / 2f, 1.5f, "$fiat $extras $height: $rows")
        }
    }
}
