package net.allod.wallet.ui

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.MultiFormatReader
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import com.journeyapps.barcodescanner.BarcodeCallback
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.Decoder
import com.journeyapps.barcodescanner.DecoderFactory
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.allod.wallet.Context
import net.allod.wallet.LocalContext

actual fun copyToClipboard(ctx: Context, label: String, text: String, sensitive: Boolean) {
    val clip = ClipData.newPlainText(label, text)
    // Marked sensitive (Android 13+), so the system clipboard preview and keyboards' clipboard
    // history do not show it.
    if (sensitive) {
        clip.description.extras = android.os.PersistableBundle().apply {
            if (Build.VERSION.SDK_INT >= 33) putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true)
            else putBoolean("android.content.extra.IS_SENSITIVE", true)
        }
    }
    ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
}

/** Empties the clipboard (Android 9+), or replaces its content with nothing. */
actual fun clearClipboard(ctx: Context) {
    val cm = ctx.getSystemService(ClipboardManager::class.java)
    runCatching {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) cm.clearPrimaryClip()
        else cm.setPrimaryClip(ClipData.newPlainText("", ""))
    }
}

actual fun clipboardText(ctx: Context): String =
    ctx.getSystemService(ClipboardManager::class.java)
        .primaryClip?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty().trim()

actual fun shareText(ctx: Context, text: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
    ctx.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

actual fun openUrl(ctx: Context, url: String): Boolean = runCatching {
    ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}.isSuccess

actual fun openStore(ctx: Context, pkg: String) {
    val market = Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$pkg")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    runCatching { ctx.startActivity(market) }.onFailure { openUrl(ctx, "https://f-droid.org/packages/$pkg/") }
}

actual fun animationsEnabled(ctx: Context): Boolean =
    Settings.Global.getFloat(ctx.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f

@Composable
actual fun BackHandler(enabled: Boolean, onBack: () -> Unit) =
    androidx.activity.compose.BackHandler(enabled, onBack)

/** Whether the phone has a network, as Android reports it. */
@Composable
actual fun rememberOnline(): Boolean {
    val ctx = LocalContext.current
    val manager = remember { ctx.getSystemService(ConnectivityManager::class.java) }
    var online by remember { mutableStateOf(manager.activeNetwork != null) }
    DisposableEffect(manager) {
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                online = true
            }

            override fun onLost(network: Network) {
                online = false
            }
        }
        manager.registerDefaultNetworkCallback(callback)
        online = manager.activeNetwork != null
        onDispose { manager.unregisterNetworkCallback(callback) }
    }
    return online
}

@Composable
actual fun rememberNotificationPermission(): () -> Unit {
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    return { if (Build.VERSION.SDK_INT >= 33) launcher.launch(Manifest.permission.POST_NOTIFICATIONS) }
}

actual val hasCamera = true

internal actual fun blurredPath(path: androidx.compose.ui.graphics.Path, w: Int, h: Int, color: Color, blur: Float): ImageBitmap {
    val bitmap = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888)
    val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
        this.color = color.toArgb()
        maskFilter = android.graphics.BlurMaskFilter(blur, android.graphics.BlurMaskFilter.Blur.NORMAL)
    }
    android.graphics.Canvas(bitmap).drawPath(path.asAndroidPath(), paint)
    return bitmap.asImageBitmap()
}

/**
 * QR only, with TRY_HARDER: without it zxing looks for finder patterns only every ~1/130 of the
 * frame height, which skips over them when the modules are a few pixels wide (a dense code such
 * as a wallet connection link, held far enough away to stay in focus), and the camera then never
 * reads it. Frames alternate between zxing's two binarizers, as the gallery import does.
 */
private object DenseQrDecoderFactory : DecoderFactory {
    override fun createDecoder(baseHints: Map<DecodeHintType, *>): Decoder {
        val hints = HashMap<DecodeHintType, Any?>(baseHints).apply {
            put(DecodeHintType.POSSIBLE_FORMATS, listOf(BarcodeFormat.QR_CODE))
            put(DecodeHintType.TRY_HARDER, true)
        }
        val reader = MultiFormatReader().apply { setHints(hints) }
        return object : Decoder(reader) {
            private var histogram = false

            override fun toBitmap(source: LuminanceSource): BinaryBitmap {
                histogram = !histogram
                return BinaryBitmap(if (histogram) GlobalHistogramBinarizer(source) else HybridBinarizer(source))
            }
        }
    }
}

/**
 * A live QR scanner in portrait (zxing's BarcodeView inside Compose): runs while the screen is
 * resumed and `active`, and reports each decoded text. Needs the camera permission.
 */
@Composable
private fun QrScanner(active: Boolean, torch: Boolean, modifier: Modifier = Modifier, onResult: (String) -> Unit) {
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
                    // Continuous focus keeps a screen held close sharp; AUTO refocuses only every 2 s.
                    cameraSettings = cameraSettings.apply { isContinuousFocusEnabled = true }
                    decoderFactory = DenseQrDecoderFactory
                    decodeContinuous(BarcodeCallback { r -> r.text?.takeIf { it.isNotBlank() }?.let { latest(it) } })
                    view = this
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
        ViewfinderOverlay(Modifier.fillMaxSize())
    }
}

@Composable
actual fun CameraView(
    active: Boolean,
    askCamera: Boolean,
    torch: Boolean,
    cameraReason: String,
    modifier: Modifier,
    onResult: (String) -> Unit,
): Boolean {
    val ctx = LocalContext.current
    var hasCamera by remember {
        mutableStateOf(ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    }
    var asked by remember { mutableStateOf(0) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        hasCamera = granted
        asked++
    }
    LaunchedEffect(Unit) { if (askCamera && !hasCamera) permission.launch(Manifest.permission.CAMERA) }
    if (hasCamera) {
        QrScanner(active = active, torch = torch, modifier = modifier, onResult = onResult)
    } else {
        NoCamera(cameraReason, "Allow camera") {
            // After two refusals Android no longer asks: open the app's settings instead.
            if (asked >= 2) {
                ctx.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${ctx.packageName}")))
            } else {
                permission.launch(Manifest.permission.CAMERA)
            }
        }
    }
    return hasCamera
}

/** Reads a QR code from a picture (gallery import); null when there is none. */
private fun decodeQrFromImage(ctx: Context, uri: Uri): String? {
    val bitmap = ctx.contentResolver.openInputStream(uri)?.use { input ->
        // Large photos: decode at most ~2000 px on the long side.
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        val bytes = input.readBytes()
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 2000) sample *= 2
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    } ?: return null
    val w = bitmap.width
    val h = bitmap.height
    val pixels = IntArray(w * h)
    bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
    return decodeQr(w, h, pixels)
}

@Composable
actual fun rememberQrPicker(onError: (String) -> Unit, onResult: (String) -> Unit): () -> Unit {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) {
            scope.launch {
                val text = withContext(Dispatchers.Default) { runCatching { decodeQrFromImage(ctx, uri) }.getOrNull() }
                if (text == null) onError("No QR code found in that picture") else onResult(text)
            }
        }
    }
    return { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
}
