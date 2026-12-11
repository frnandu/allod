package net.allod.wallet.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asComposeImageBitmap
import androidx.compose.ui.graphics.asSkiaPath
import androidx.compose.ui.graphics.toArgb
import java.awt.Desktop
import java.awt.FileDialog
import java.awt.Frame
import java.awt.Toolkit
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.StringSelection
import java.io.File
import java.net.URI
import javax.imageio.ImageIO
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.allod.wallet.Context
import net.allod.wallet.Wallets
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.Canvas
import org.jetbrains.skia.FilterBlurMode
import org.jetbrains.skia.MaskFilter
import org.jetbrains.skia.Paint

private val clipboard get() = Toolkit.getDefaultToolkit().systemClipboard

/** The desktop clipboard has no "sensitive" flag; secrets are still cleared after a minute. */
actual fun copyToClipboard(ctx: Context, label: String, text: String, sensitive: Boolean) {
    runCatching { clipboard.setContents(StringSelection(text), null) }
}

actual fun clearClipboard(ctx: Context) {
    runCatching { clipboard.setContents(StringSelection(""), null) }
}

actual fun clipboardText(ctx: Context): String = runCatching {
    (clipboard.getData(DataFlavor.stringFlavor) as? String).orEmpty().trim()
}.getOrDefault("")

/** No share sheet on the desktop: the text goes to the clipboard. */
actual fun shareText(ctx: Context, text: String) {
    copyToClipboard(ctx, "Shared", text, sensitive = false)
    Wallets.log("Copied to the clipboard")
}

/** The desktop's handler for the link (xdg-open on Linux, which also knows custom schemes). */
actual fun openUrl(ctx: Context, url: String): Boolean {
    val viaXdg = runCatching {
        ProcessBuilder("xdg-open", url).redirectErrorStream(true).start()
    }.isSuccess
    if (viaXdg) return true
    return runCatching {
        if (!Desktop.isDesktopSupported() || !Desktop.getDesktop().isSupported(Desktop.Action.BROWSE)) error("no browser")
        Desktop.getDesktop().browse(URI(url))
    }.isSuccess
}

actual fun openStore(ctx: Context, pkg: String) {
    openUrl(ctx, "https://f-droid.org/packages/$pkg/")
}

actual fun animationsEnabled(ctx: Context): Boolean = true

/**
 * Back on the desktop: Escape, and the mouse's back button. The newest enabled handler gets it,
 * as with Android's back gesture; the window forwards the keys to [DesktopBack.back].
 */
object DesktopBack {
    private val handlers = mutableListOf<Handler>()

    class Handler(var enabled: Boolean, var onBack: () -> Unit)

    internal fun add(h: Handler) = synchronized(handlers) { handlers += h }
    internal fun remove(h: Handler) = synchronized(handlers) { handlers -= h }

    /** True when a handler took it. */
    fun back(): Boolean {
        val h = synchronized(handlers) { handlers.lastOrNull { it.enabled } } ?: return false
        h.onBack()
        return true
    }
}

@Composable
actual fun BackHandler(enabled: Boolean, onBack: () -> Unit) {
    val current by rememberUpdatedState(onBack)
    val handler = remember { DesktopBack.Handler(enabled) { current() } }
    SideEffect { handler.enabled = enabled }
    DisposableEffect(handler) {
        DesktopBack.add(handler)
        onDispose { DesktopBack.remove(handler) }
    }
}

/** The desktop does not watch the network: requests that fail say so themselves. */
@Composable
actual fun rememberOnline(): Boolean = true

@Composable
actual fun rememberNotificationPermission(): () -> Unit = {}

actual val hasCamera = false

internal actual fun blurredPath(path: androidx.compose.ui.graphics.Path, w: Int, h: Int, color: Color, blur: Float): ImageBitmap {
    val bitmap = Bitmap().apply { allocN32Pixels(w, h) }
    val paint = Paint().apply {
        isAntiAlias = true
        this.color = color.toArgb()
        // Android's BlurMaskFilter radius as Skia's sigma.
        maskFilter = MaskFilter.makeBlur(FilterBlurMode.NORMAL, blur * 0.57735f + 0.5f)
    }
    Canvas(bitmap).drawPath(path.asSkiaPath(), paint)
    bitmap.setImmutable()
    return bitmap.asComposeImageBitmap()
}

/** No camera on the desktop: the code is pasted, typed or read from a picture. */
@Composable
actual fun CameraView(
    active: Boolean,
    askCamera: Boolean,
    torch: Boolean,
    cameraReason: String,
    modifier: Modifier,
    onResult: (String) -> Unit,
): Boolean {
    NoCamera("Paste or type the code, or import a picture of the QR code.", null) {}
    return false
}

@Composable
actual fun rememberQrPicker(onError: (String) -> Unit, onResult: (String) -> Unit): () -> Unit {
    val scope = rememberCoroutineScope()
    return {
        scope.launch {
            val file = withContext(Dispatchers.IO) { pickImage() } ?: return@launch
            val text = withContext(Dispatchers.Default) { runCatching { decodeQrFile(file) }.getOrNull() }
            if (text == null) onError("No QR code found in that picture") else onResult(text)
        }
    }
}

private fun pickImage(): File? {
    val dialog = FileDialog(null as Frame?, "Import a QR code", FileDialog.LOAD)
    dialog.setFilenameFilter { _, name -> name.lowercase().substringAfterLast('.') in setOf("png", "jpg", "jpeg", "gif", "bmp") }
    dialog.isVisible = true
    val name = dialog.file ?: return null
    return File(dialog.directory, name)
}

private fun decodeQrFile(file: File): String? {
    var image = ImageIO.read(file) ?: return null
    // Large photos: at most ~2000 px on the long side.
    val scale = 2000.0 / maxOf(image.width, image.height)
    if (scale < 1) {
        val w = (image.width * scale).toInt()
        val h = (image.height * scale).toInt()
        val small = java.awt.image.BufferedImage(w, h, java.awt.image.BufferedImage.TYPE_INT_ARGB)
        small.createGraphics().apply { drawImage(image, 0, 0, w, h, null); dispose() }
        image = small
    }
    val pixels = image.getRGB(0, 0, image.width, image.height, null, 0, image.width)
    return decodeQr(image.width, image.height, pixels)
}
