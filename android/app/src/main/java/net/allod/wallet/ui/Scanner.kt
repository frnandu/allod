package net.allod.wallet.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.MultiFormatReader
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import com.journeyapps.barcodescanner.BarcodeCallback
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.DefaultDecoderFactory

/**
 * A live QR scanner in portrait (zxing's BarcodeView inside Compose): runs while the screen is
 * resumed and `active`, and reports each decoded text. Needs the camera permission.
 */
@Composable
fun QrScanner(active: Boolean, torch: Boolean, modifier: Modifier = Modifier, onResult: (String) -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val latest by rememberUpdatedState(onResult)
    var view by remember { mutableStateOf<BarcodeView?>(null) }
    var resumed by remember { mutableStateOf(lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) }

    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, e ->
            when (e) {
                Lifecycle.Event.ON_RESUME -> resumed = true
                Lifecycle.Event.ON_PAUSE -> resumed = false
                else -> {}
            }
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            view?.pause()
        }
    }
    LaunchedEffect(view, resumed, active) {
        val v = view ?: return@LaunchedEffect
        if (resumed && active) v.resume() else v.pause()
    }
    LaunchedEffect(view, torch) { runCatching { view?.setTorch(torch) } }

    Box(modifier) {
        AndroidView(
            factory = { ctx ->
                BarcodeView(ctx).apply {
                    decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
                    decodeContinuous(BarcodeCallback { r -> r.text?.takeIf { it.isNotBlank() }?.let { latest(it) } })
                    view = this
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
        ViewfinderOverlay(Modifier.fillMaxSize())
    }
}

/** Dims everything but a rounded square in the middle, with teal corner marks. */
@Composable
fun ViewfinderOverlay(modifier: Modifier = Modifier) {
    val accent = Teal
    Canvas(modifier.graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }) {
        val side = size.minDimension * 0.68f
        val topLeft = Offset((size.width - side) / 2, (size.height - side) / 2.4f)
        val radius = 28.dp.toPx()
        drawRect(Color.Black.copy(alpha = 0.55f))
        drawRoundRect(Color.Transparent, topLeft, Size(side, side), CornerRadius(radius), blendMode = BlendMode.Clear)
        // Corner marks, following the rounded corners.
        val len = side * 0.16f
        val l = topLeft.x
        val t = topLeft.y
        val r = l + side
        val b = t + side
        val d = radius * 2
        val marks = androidx.compose.ui.graphics.Path().apply {
            moveTo(l, t + len); lineTo(l, t + radius)
            arcTo(androidx.compose.ui.geometry.Rect(l, t, l + d, t + d), 180f, 90f, false); lineTo(l + len, t)
            moveTo(r - len, t); lineTo(r - radius, t)
            arcTo(androidx.compose.ui.geometry.Rect(r - d, t, r, t + d), 270f, 90f, false); lineTo(r, t + len)
            moveTo(r, b - len); lineTo(r, b - radius)
            arcTo(androidx.compose.ui.geometry.Rect(r - d, b - d, r, b), 0f, 90f, false); lineTo(r - len, b)
            moveTo(l + len, b); lineTo(l + radius, b)
            arcTo(androidx.compose.ui.geometry.Rect(l, b - d, l + d, b), 90f, 90f, false); lineTo(l, b - len)
        }
        drawPath(marks, accent, style = Stroke(width = 5.dp.toPx(), cap = StrokeCap.Round))
    }
}

/** Reads a QR code from a picture (gallery import); null when there is none. */
fun decodeQrFromImage(ctx: Context, uri: Uri): String? {
    val bitmap = ctx.contentResolver.openInputStream(uri)?.use { input ->
        // Large photos: decode at most ~2000 px on the long side.
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        val bytes = input.readBytes()
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 2000) sample *= 2
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    } ?: return null
    return decodeQr(bitmap)
}

private fun decodeQr(bitmap: Bitmap): String? {
    val w = bitmap.width
    val h = bitmap.height
    val pixels = IntArray(w * h)
    bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
    val source: LuminanceSource = RGBLuminanceSource(w, h, pixels)
    val hints = mapOf(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
        DecodeHintType.TRY_HARDER to true,
    )
    val reader = MultiFormatReader().apply { setHints(hints) }
    for (src in listOf(source, source.invert())) {
        for (binarizer in listOf(HybridBinarizer(src), GlobalHistogramBinarizer(src))) {
            val text = runCatching { reader.decodeWithState(BinaryBitmap(binarizer)).text }.getOrNull()
            reader.reset()
            if (!text.isNullOrBlank()) return text
        }
    }
    return null
}
