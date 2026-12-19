package net.allod.wallet.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.Test
import org.jetbrains.skia.EncodedImageFormat

/**
 * Renders the app's own screens of a tap (ArrivingPane for the payee; the Sending and Paid screens
 * of SendScreens.kt for the payer, with TravelingAmount and TapLight) frame by frame to PNGs, for
 * the preview video. The Sending screen is copied from SendScreens.kt's `sending != null` branch.
 */
class NfcFrames {
    private val out = File(System.getenv("NFC_OUT") ?: "/tmp/nfc-frames")
    private val fps = 30
    private val touch = 210
    private val pay = 270
    private val flight = 340
    private val last = 520

    private fun run(name: String, content: @androidx.compose.runtime.Composable (frame: Int) -> Unit) {
        Appearance.mode.value = Appearance.Mode.DARK
        val dir = File(out, name).apply { deleteRecursively(); mkdirs() }
        var frame by mutableStateOf(0)
        val scene = ImageComposeScene(720, 1562, Density(2f)) {
            AllodTheme {
                Surface(color = Color.Transparent, contentColor = MaterialTheme.colorScheme.onBackground, modifier = Modifier.fillMaxSize()) {
                    Box(Modifier.fillMaxSize()) {
                        content(frame)
                        TapLight.Overlay()
                    }
                }
            }
        }
        for (f in 0..last) {
            frame = f
            if (f == touch) TapLight.flash()
            val image = scene.render(f * 1_000_000_000L / fps)
            // The grains are made on another thread: give it time while they matter.
            if (f in (touch - 10)..(flight + 35)) Thread.sleep(60)
            if (f >= touch - 20) File(dir, "%04d.png".format(f)).writeBytes(image.encodeToData(EncodedImageFormat.PNG)!!.bytes)
        }
        scene.close()
    }

    @Test
    fun payer() = run("payer") { f ->
        when {
            f < pay -> {}
            f < flight -> key("sending") {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    Column(Modifier.fillMaxSize().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) { TravelingAmount(21_000, null, Travel.SENDING) }
                        Box(Modifier.fillMaxWidth().height(52.dp), contentAlignment = Alignment.Center) {
                            Text("Sending…", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
            else -> key("paid") {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    PaidScreen(Nav(), 21_000_000, null, "you@allod.me", tapped = true, fiat = null)
                }
            }
        }
    }

    @Test
    fun payee() = run("payee") { f ->
        if (f >= pay + 15) ArrivingPane(21_000, null, if (f >= flight + 30) 21_000 else null, 90, onShowCode = {}, onDone = {})
    }
}
