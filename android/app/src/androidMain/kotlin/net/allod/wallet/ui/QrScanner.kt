package net.allod.wallet.ui

import android.graphics.Bitmap
import android.hardware.camera2.CaptureRequest
import android.util.Size
import androidx.camera.camera2.interop.Camera2CameraControl
import androidx.camera.camera2.interop.CaptureRequestOptions
import androidx.camera.camera2.interop.ExperimentalCamera2Interop
import androidx.camera.core.ImageProxy
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.view.CameraController
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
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
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import net.allod.wallet.LocalContext
import zxingcpp.BarcodeReader
import java.util.concurrent.Executors

/**
 * QR codes only, with zxing-cpp: unlike the Java zxing it reads codes that are motion-blurred,
 * unevenly lit or inverted (light on dark), in about the same time per frame.
 */
private val qrReader by lazy {
    BarcodeReader(
        BarcodeReader.Options(
            formats = setOf(BarcodeReader.Format.QR_CODE),
            tryHarder = true,
            tryRotate = true,
            tryInvert = true,
            tryDownscale = true,
            maxNumberOfSymbols = 1,
            textMode = BarcodeReader.TextMode.PLAIN,
        ),
    )
}

private fun List<BarcodeReader.Result>.text(): String? = firstNotNullOfOrNull { r -> r.text?.takeIf { it.isNotBlank() } }

/** Reads a QR code from a picture; null when there is none. */
internal fun readQr(bitmap: Bitmap): String? = qrReader.read(bitmap).text()

/** Reads a QR code from the part of a camera frame that the preview shows; null when there is none. */
private fun readQr(frame: ImageProxy): String? = runCatching { qrReader.read(frame).text() }.getOrNull()

/** 16:9 for preview and analysis alike, so that both see the same part of the scene. */
private fun wide(size: Size? = null): ResolutionSelector = ResolutionSelector.Builder()
    .setAspectRatioStrategy(AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY)
    .apply {
        if (size != null) {
            setResolutionStrategy(ResolutionStrategy(size, ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER))
        }
    }
    .build()

/**
 * Keeps the camera at a steady 30 frames a second where it can. Left alone it slows down in dim
 * light, to 15 or fewer, to expose each frame for longer, which smears a code in a moving hand.
 * A darker, noisier frame is still readable; a smeared one is not.
 */
@androidx.annotation.OptIn(ExperimentalCamera2Interop::class)
private fun limitExposure(controller: CameraController) {
    val range = controller.cameraInfo?.supportedFrameRateRanges
        ?.filter { it.upper == 30 }
        ?.maxByOrNull { it.lower } ?: return
    val control = controller.cameraControl ?: return
    Camera2CameraControl.from(control).setCaptureRequestOptions(
        CaptureRequestOptions.Builder()
            .setCaptureRequestOption(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, range)
            .build(),
    )
}

/**
 * A live QR scanner (CameraX): shows the camera while the screen is started and reports each
 * decoded text while `active`. The code may be anywhere in the picture; tap to focus, pinch to
 * zoom. Needs the camera permission.
 */
@Composable
internal fun QrScanner(active: Boolean, torch: Boolean, modifier: Modifier = Modifier, onResult: (String) -> Unit) {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val latest by rememberUpdatedState(onResult)
    val reading by rememberUpdatedState(active)
    var streaming by remember { mutableStateOf(false) }
    val controller = remember(ctx) {
        LifecycleCameraController(ctx).apply {
            setEnabledUseCases(CameraController.IMAGE_ANALYSIS)
            previewResolutionSelector = wide()
            // Enough pixels for a dense code (a wallet connection link) held at arm's length.
            imageAnalysisResolutionSelector = wide(Size(1920, 1080))
        }
    }

    DisposableEffect(controller, owner) {
        val main = ContextCompat.getMainExecutor(ctx)
        val worker = Executors.newSingleThreadExecutor()
        // Frames that arrive while one is being read are dropped, so the next one is always fresh.
        controller.setImageAnalysisAnalyzer(worker) { frame ->
            val text = frame.use { if (reading) readQr(it) else null }
            if (text != null) main.execute { if (reading) latest(text) }
        }
        controller.bindToLifecycle(owner)
        onDispose {
            controller.clearImageAnalysisAnalyzer()
            controller.unbind()
            worker.shutdown()
        }
    }
    // The camera forgets both when it closes (app in the background), so set them on every start.
    LaunchedEffect(controller, streaming) { if (streaming) runCatching { limitExposure(controller) } }
    LaunchedEffect(controller, streaming, torch) { if (streaming) controller.enableTorch(torch) }

    Box(modifier) {
        AndroidView(
            factory = { c ->
                PreviewView(c).apply {
                    // A TextureView: a SurfaceView would not fade with the screen.
                    implementationMode = PreviewView.ImplementationMode.COMPATIBLE
                    scaleType = PreviewView.ScaleType.FILL_CENTER
                    this.controller = controller
                    previewStreamState.observe(owner) { streaming = it == PreviewView.StreamState.STREAMING }
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
        ViewfinderOverlay(Modifier.fillMaxSize())
    }
}
