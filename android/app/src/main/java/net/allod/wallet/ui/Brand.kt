package net.allod.wallet.ui

import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import net.allod.wallet.Wallets

/** The orange of the logo's ball. */
val LogoOrange = Color(0xFFFF9C0A)
private val LogoCream = Color(0xFFF7F6F0)
private val LogoTeal = Color(0xFF007B76)

// The logo's glyph in its 1024 viewBox (web/public/icon.svg).
private const val A_OUTER = "M462,348H562L846,785H706L512,486L318,785H178Z"
private const val A_BAR = "M450,645H574L581,785H443Z"

/** The app icon in small: the teal tile (radial gradient as in icon.svg) with the cream A and orange ball. */
@Composable
fun LogoTile(size: Dp = 34.dp, modifier: Modifier = Modifier) {
    val outer = remember { PathParser().parsePathString(A_OUTER).toPath().apply { fillType = PathFillType.EvenOdd } }
    val bar = remember { PathParser().parsePathString(A_BAR).toPath() }
    Canvas(modifier.size(size)) {
        val s = this.size.minDimension
        drawRoundRect(
            Brush.radialGradient(
                0f to Color(0xFF009F96),
                0.55f to LogoTeal,
                1f to Color(0xFF004C49),
                center = Offset(s * 0.65f, s * 0.12f),
                radius = s * 1.05f,
            ),
            cornerRadius = androidx.compose.ui.geometry.CornerRadius(s * 0.28f),
        )
        // icon.svg's layout: the glyph at 80% around the middle of the 1024 box.
        val k = s / 1024f * 0.8f
        val off = s * 0.1f
        translate(off, off) {
            scale(k, k, pivot = Offset.Zero) {
                drawCircle(LogoOrange, radius = 91f, center = Offset(512f, 237f))
                drawPath(outer, LogoCream)
                drawPath(bar, LogoCream)
            }
        }
    }
}

/** "allod" in the logo's typeface (as on the splash screen). */
@Composable
fun Wordmark(modifier: Modifier = Modifier, size: androidx.compose.ui.unit.TextUnit = 24.sp) {
    androidx.compose.material3.Text(
        "allod",
        modifier = modifier,
        fontFamily = androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(me.allod.R.font.allod_geometric)),
        fontSize = size,
        color = if (Appearance.isDark()) LogoCream else LogoTeal,
    )
}

private class Ghost(val image: ImageBitmap, val unit: Float, val pad: Float)

// Logo units (1024 box) per dp for the A behind the balance: about 280 dp wide.
private const val GHOST_SCALE = 0.42f
private const val GHOST_BLUR_DP = 12f

/**
 * The logo's A, drawn once into a bitmap with a Gaussian blur (BlurMaskFilter on a software
 * canvas works on every Android version, unlike Modifier.blur before 12).
 */
private fun blurredA(density: Float, color: Color): Ghost {
    val unit = GHOST_SCALE * density
    val blur = GHOST_BLUR_DP * density
    val pad = blur * 3
    val w = ((846f - 178f) * unit + 2 * pad).toInt()
    val h = ((785f - 348f) * unit + 2 * pad).toInt()
    val bitmap = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888)
    val canvas = android.graphics.Canvas(bitmap)
    val m = android.graphics.Matrix().apply {
        setScale(unit, unit)
        postTranslate(pad - 178f * unit, pad - 348f * unit)
    }
    val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
        this.color = color.toArgb()
        maskFilter = android.graphics.BlurMaskFilter(blur, android.graphics.BlurMaskFilter.Blur.NORMAL)
    }
    // One path, so the bar and the legs do not overlap into a darker seam.
    val glyph = android.graphics.Path().apply {
        addPath(PathParser().parsePathString(A_OUTER).toPath().apply { fillType = PathFillType.EvenOdd }.asAndroidPath())
        op(PathParser().parsePathString(A_BAR).toPath().asAndroidPath(), android.graphics.Path.Op.UNION)
        transform(m)
    }
    canvas.drawPath(glyph, paint)
    return Ghost(bitmap.asImageBitmap(), unit, pad)
}

/**
 * A soft orange glow behind the content (the balance), from the logo's ball, with the logo's A
 * out of focus below it. It breathes
 * slowly (one cycle about every 6 s) and brightens for a moment when a payment for `walletId`
 * arrives. Still when Android's animations are turned off.
 */
@Composable
fun Modifier.sunrise(walletId: String): Modifier {
    val ctx = LocalContext.current
    val dark = Appearance.isDark()
    val animate = remember {
        Settings.Global.getFloat(ctx.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f
    }
    // Read only while drawing: the glow redraws each frame, the screen does not recompose.
    val breathState = if (animate) {
        val t = rememberInfiniteTransition(label = "sunrise")
        t.animateFloat(0f, 1f, infiniteRepeatable(tween(3000, easing = FastOutSlowInEasing), RepeatMode.Reverse), label = "breath")
    } else {
        remember { androidx.compose.runtime.mutableFloatStateOf(0.5f) }
    }
    val flash = remember { Animatable(0f) }
    LaunchedEffect(walletId, animate) {
        if (!animate) return@LaunchedEffect
        Wallets.paymentEvents.collect { id ->
            if (id == walletId) {
                flash.animateTo(1f, tween(400, easing = LinearEasing))
                flash.animateTo(0f, tween(1600, easing = FastOutSlowInEasing))
            }
        }
    }
    val base = if (dark) 0.22f else 0.16f
    val density = LocalDensity.current.density
    val ghost = remember(density, dark) { blurredA(density, if (dark) LogoCream.copy(alpha = 0.13f) else LogoTeal.copy(alpha = 0.09f)) }
    return drawBehind {
        // The A, out of focus, under the glow as under the ball in the logo.
        val ball = Offset(size.width / 2, size.height / 2)
        drawImage(
            ghost.image,
            topLeft = Offset(ball.x - (512f - 178f) * ghost.unit - ghost.pad, ball.y + (348f - 237f) * ghost.unit - ghost.pad),
        )
        val breath = breathState.value
        val strength = (base * (0.85f + 0.15f * breath) + 0.18f * flash.value).coerceAtMost(0.6f)
        val radius = 170.dp.toPx() * (0.94f + 0.08f * breath + 0.12f * flash.value)
        val center = Offset(size.width / 2, size.height / 2)
        drawCircle(
            Brush.radialGradient(
                0f to LogoOrange.copy(alpha = strength),
                0.35f to LogoOrange.copy(alpha = strength * 0.55f),
                0.7f to LogoOrange.copy(alpha = strength * 0.15f),
                1f to Color.Transparent,
                center = center,
                radius = radius,
            ),
            radius = radius,
            center = center,
        )
    }
}
