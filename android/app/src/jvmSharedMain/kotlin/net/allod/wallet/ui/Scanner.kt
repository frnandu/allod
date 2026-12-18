package net.allod.wallet.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.MultiFormatReader
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.allod.wallet.LocalContext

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

/** Reads a QR code from a picture's ARGB pixels (the desktop's import); null when there is none. */
fun decodeQr(w: Int, h: Int, pixels: IntArray): String? {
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

/**
 * The full-screen camera with a title bar, a status line and round actions below, as used to pay
 * and to connect a wallet. Asks for the camera when first shown if `askCamera`. `status`: a line
 * above the hint, shown with or without a camera.
 */
@Composable
fun ScanSurface(
    title: String,
    hint: String,
    cameraReason: String,
    active: Boolean,
    askCamera: Boolean,
    busy: String?,
    error: String?,
    onDismissError: () -> Unit,
    onBack: (() -> Unit)?,
    onResult: (String) -> Unit,
    status: @Composable () -> Unit = {},
    actions: @Composable RowScope.() -> Unit,
) {
    var torch by remember { mutableStateOf(false) }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        val hasCamera = CameraView(
            active = active,
            askCamera = askCamera,
            torch = torch,
            cameraReason = cameraReason,
            modifier = Modifier.fillMaxSize(),
            onResult = onResult,
        )

        // Top bar over the camera.
        Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (onBack != null) {
                IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = Color.White) }
            } else {
                Spacer(Modifier.width(16.dp))
            }
            Text(title, color = Color.White, style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            if (hasCamera) {
                IconButton(onClick = { torch = !torch }) {
                    Icon(AppIcons.Flash, if (torch) "Torch off" else "Torch on", tint = if (torch) Color(0xFFFFD54F) else Color.White)
                }
            }
        }

        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(horizontal = 20.dp, vertical = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (busy == null) status()
            when {
                busy != null -> StatusCard {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(12.dp))
                    Text(busy, style = MaterialTheme.typography.bodyMedium)
                }
                error != null -> StatusCard(onClick = onDismissError) {
                    Text(error!!, color = Danger, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                }
                hasCamera -> Text(
                    hint,
                    color = Color.White,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly, content = actions)
        }
    }
}

/** Picks a picture and reads its QR code. */
@Composable
expect fun rememberQrPicker(onError: (String) -> Unit, onResult: (String) -> Unit): () -> Unit

/**
 * The camera with a viewfinder, reporting each decoded text while `active`; when the camera
 * cannot be used, `cameraReason` and a way to allow it (or, on the desktop, a hint to use the
 * buttons). Returns whether the camera is on.
 */
@Composable
expect fun CameraView(
    active: Boolean,
    askCamera: Boolean,
    torch: Boolean,
    cameraReason: String,
    modifier: Modifier,
    onResult: (String) -> Unit,
): Boolean

/** Shown instead of the camera: an icon, the reason and an optional button. */
@Composable
fun NoCamera(text: String, button: String?, onClick: () -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(AppIcons.QrScan, null, Modifier.size(56.dp), tint = Color.White.copy(alpha = 0.8f))
        Spacer(Modifier.height(16.dp))
        Text(
            text,
            color = Color.White,
            style = MaterialTheme.typography.bodyLarge,
            textAlign = TextAlign.Center,
        )
        if (button != null) {
            Spacer(Modifier.height(16.dp))
            GradientButton(onClick = onClick) { Text(button) }
        }
    }
}

/** A round button over the camera, with its label under it. */
@Composable
fun ScanAction(label: String, icon: androidx.compose.ui.graphics.vector.ImageVector, onClick: () -> Unit) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Surface(
            onClick = onClick,
            shape = CircleShape,
            color = Color.White.copy(alpha = 0.16f),
            border = androidx.compose.foundation.BorderStroke(1.dp, Color.White.copy(alpha = 0.35f)),
            modifier = Modifier.size(64.dp),
        ) {
            Box(contentAlignment = Alignment.Center) { Icon(icon, label, Modifier.size(28.dp), tint = Color.White) }
        }
        Spacer(Modifier.height(8.dp))
        Text(label, color = Color.White, style = MaterialTheme.typography.labelLarge)
    }
}

/** A card above the buttons for progress or an error; tapping an error hides it. */
@Composable
private fun StatusCard(onClick: (() -> Unit)? = null, content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically, content = content)
    }
}
