package net.allod.wallet.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.PointMode
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.layer.CompositingStrategy
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.random.Random
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.allod.wallet.Fiat
import net.allod.wallet.LocalContext
import net.allod.wallet.Units

/** How an amount goes from the payer's phone to the payee's. */
enum class Travel {
    /** The payer's wallet is paying: grains rise from the digits and slowly begin to empty them. */
    SENDING,

    /** The payee's, until the payment is there: unfilled digits that grains slowly begin to fill. */
    WAITING,

    /** What stood for an amount that is there now: it fades, and the grains on their way still land. */
    GIVES_WAY,

    /** Paid: what is left of the digits wears away from the top and streams over the screen's top edge. */
    LEAVES,

    /** Received: the stream comes in over the top edge and builds the digits from the bottom. */
    ARRIVES,

    /**
     * Nothing came of sending or waiting: no new grains follow, and once those on their way are
     * over the edge or have landed, what is in the digits melts.
     */
    MELTS,
}

internal const val FLIGHT_MS = 3200

/** The rest of an amount that was waited for, and how much of that time the grains take to speed up. */
internal const val SETTLE_MS = 2400
private const val SPEED_UP_MS = 1600f

/** One grain's fall while waiting. */
internal const val FALL_MS = 2600f

/** One grain's rise while paying. */
internal const val RISE_MS = 2200L

/** How long the digits take to melt. */
internal const val MELT_MS = 3200

/** How visible the unfilled digits are. */
private const val GHOST = 0.2f

/** The ring that spreads from the top edge, where the phones touch, as the money crosses it. */
private const val RING_MS = 900f
private const val GLOW_MS = 1700f

/** The most particles drawn: enough for a dense stream, few enough for older phones. */
private const val MAX_PARTICLES = 4000

/**
 * An amount on its way between two phones that tapped, written only once: as `fiat`, if given.
 * [Travel.LEAVES] and [Travel.ARRIVES] are only for money that did move, as the wallet confirmed;
 * `onEnd` is called once they are over, also when they could not be shown. `hurried`: an arrival
 * that was waited for already.
 */
@Composable
fun TravelingAmount(sats: Long, fiat: String?, travel: Travel, hurried: Boolean = false, onEnd: () -> Unit = {}) =
    Traveling(listOf(sats, fiat, rememberWriting()), travel, hurried, onEnd) {
        Enlarged(1.5f, sats, fiat)
    }

/** How tall a digit is, in parts of the font size (Manrope). */
private const val DIGIT = 0.72f

/**
 * [AmountDisplay] at `scale` times its size, or as large as fits the width. Its middle is that of
 * the digits, not of the line they are in, which has more room above them than below.
 */
@Composable
internal fun Enlarged(scale: Float, sats: Long, fiat: String?) {
    val usual = LocalDensity.current
    val style = MaterialTheme.typography.displayMedium
    val measurer = rememberTextMeasurer()
    SubcomposeLayout { constraints ->
        fun measured(slot: Int, by: Float): Pair<Placeable, Density> {
            val density = Density(usual.density * by, usual.fontScale)
            return subcompose(slot) {
                CompositionLocalProvider(LocalDensity provides density) { Box { AmountDisplay(sats, second = false, fiat = fiat) } }
            }.single().measure(Constraints()) to density
        }
        var (amount, density) = measured(0, scale)
        if (amount.width > constraints.maxWidth) {
            measured(1, scale * constraints.maxWidth / amount.width * 0.98f).let { amount = it.first; density = it.second }
        }
        val baseline = measurer.measure("0", style, density = density).firstBaseline
        val middle = baseline - with(density) { style.fontSize.toPx() } * DIGIT / 2
        val half = ceil(max(middle, amount.height - middle)).toInt()
        layout(amount.width, 2 * half) { amount.place(0, (half - middle).roundToInt()) }
    }
}

/**
 * A screen around an amount on its way, whose middle is exactly that of the screen, also where
 * the system's bars at the top and bottom differ in height. `above` and `below` are next to it,
 * `bottom` at the lower end; what they hold does not move it. On a screen too low for `above` (a
 * phone on its side) that is made smaller.
 */
@Composable
internal fun AmountInTheMiddle(
    // What AppRoot keeps free around all screens.
    bars: WindowInsets = WindowInsets.safeDrawing,
    above: @Composable () -> Unit = {},
    below: @Composable () -> Unit = {},
    bottom: @Composable () -> Unit,
    amount: @Composable () -> Unit,
) {
    Layout(
        listOf(above, { Box(contentAlignment = Alignment.Center) { amount() } }, below, bottom),
        Modifier.fillMaxSize().padding(24.dp),
    ) { (aboves, amounts, belows, bottoms), constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val up = aboves.map { it.measure(loose) }
        val middle = amounts.single().measure(loose)
        val down = belows.map { it.measure(loose) }
        val last = bottoms.map { it.measure(loose) }
        val width = constraints.maxWidth
        val height = constraints.maxHeight
        layout(width, height) {
            val gap = 12.dp.roundToPx()
            val center = (height + bars.getBottom(this@Layout) - bars.getTop(this@Layout)) / 2f
            val y = (center - middle.height / 2f).roundToInt()
            fun Placeable.centered(y: Int) = place((width - this.width) / 2, y)
            middle.centered(y)
            var at = y - gap
            val fits = minOf(1f, max(0f, at.toFloat()) / max(1, up.sumOf { it.height }))
            for (p in up.reversed()) {
                at -= (p.height * fits).roundToInt()
                p.placeWithLayer((width - p.width) / 2, at) {
                    scaleX = fits
                    scaleY = fits
                    transformOrigin = TransformOrigin(0.5f, 0f)
                }
            }
            at = y + middle.height + gap
            for (p in down) {
                p.centered(at)
                at += p.height
            }
            for (p in last) p.centered(height - p.height)
        }
    }
}

/** Stands for an amount that is not known before it arrives: an unfilled bolt. */
@Composable
fun TravelingUnknown(travel: Travel, onEnd: () -> Unit = {}) = Traveling("bolt", travel, false, onEnd) {
    Icon(AppIcons.Bolt, null, Modifier.size(84.dp), tint = MaterialTheme.colorScheme.onBackground)
}

/** `what`: tells one content from another, to use its grains again on the next screen. */
@Composable
private fun Traveling(what: Any, travel: Travel, hurried: Boolean, onEnd: () -> Unit, content: @Composable () -> Unit) {
    val end by rememberUpdatedState(onEnd)
    val text = rememberGraphicsLayer()
    val worn = rememberGraphicsLayer()
    val ghost = rememberGraphicsLayer()
    val density = LocalDensity.current.density
    val look = listOf(what, density, MaterialTheme.colorScheme.onBackground)
    var top by remember { mutableStateOf(0f) }
    var screenWidth by remember { mutableStateOf(0f) }
    var recorded by remember { mutableStateOf(false) }
    var particles by remember { mutableStateOf(Particles.kept(look)) }
    val time = remember { Animatable(0f) }
    var clock by remember { mutableLongStateOf(0L) }
    // Rising grains come in softly, and go on from one screen to the next without a jump.
    val rising = remember { Animatable(if (travel == Travel.LEAVES) 1f else 0f) }
    val fade = remember { Animatable(1f) }
    // While waiting: for how long, and how many falls' time that is.
    var waited by remember { mutableFloatStateOf(0f) }
    var falling by remember { mutableFloatStateOf(0f) }
    // For how long the wallet has been paying: what leaves goes on from where that got to.
    var paying by remember { mutableFloatStateOf(if (travel == Travel.LEAVES) particles?.paidFor ?: 0f else 0f) }
    // Since when no new grains follow, on `clock`.
    var lastAt by remember { mutableStateOf<Long?>(null) }
    var over by remember { mutableStateOf(false) }
    val now by rememberUpdatedState(travel)
    // What comes before the melting: the last grain's way.
    fun lastWay() = if (waited > 0f) FALL_MS else if (paying > 0f) RISE_MS.toFloat() else 0f

    LaunchedEffect(over) {
        var last = 0L
        while (!over) withFrameMillis {
            val passed = if (last == 0L) 0f else (it - last).toFloat()
            last = it
            clock = it
            if (now == Travel.MELTS) {
                if (lastAt == null) lastAt = it
            } else lastAt?.let { since ->
                // Waiting again, after another tap: from where the grains have got to.
                falling += ((it - since) / FALL_MS).coerceAtMost(1f)
                lastAt = null
            }
            if (now == Travel.WAITING) {
                waited += passed
                falling += passed / FALL_MS
            }
            if (now == Travel.SENDING) particles?.let { p ->
                paying += passed
                p.paidFor = paying
            }
        }
    }
    LaunchedEffect(travel) {
        try {
            if (particles == null) {
                snapshotFlow { recorded }.first { it }
                // One more frame, so the recording is complete.
                withFrameMillis {}
                val picture = text.toImageBitmap()
                particles = withContext(Dispatchers.Default) {
                    val pixels = picture.toPixelMap()
                    Particles.of(pixels.width, pixels.height, density) { x, y -> pixels[x, y] }
                }.also { it.keep(look) }
            }
            when (travel) {
                // Another tap can come while what the last one left melts.
                Travel.WAITING -> time.snapTo(0f)
                Travel.SENDING -> rising.animateTo(1f, tween(600))
                Travel.MELTS -> time.animateTo(1f, tween(lastWay().toInt() + MELT_MS, easing = LinearEasing))
                Travel.GIVES_WAY -> {
                    launch { fade.animateTo(0f, tween(700)) }
                    time.animateTo(1f, tween(SETTLE_MS, easing = { settledAfter(it * SETTLE_MS) }))
                }
                else -> if (hurried || waited > 0f) {
                    time.animateTo(1f, tween(SETTLE_MS, easing = { settledAfter(it * SETTLE_MS) }))
                } else {
                    time.animateTo(1f, tween(FLIGHT_MS, easing = LinearEasing))
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // It could not be turned into a picture: do without the flight.
            time.snapTo(1f)
        }
        if (travel == Travel.LEAVES || travel == Travel.ARRIVES || travel == Travel.MELTS) {
            over = true
            end()
        }
    }

    val light = crossingColor()
    Box(
        Modifier.onGloballyPositioned {
            top = it.positionInRoot().y
            screenWidth = it.findRootCoordinates().size.width.toFloat()
        }.drawWithContent {
            text.record { this@drawWithContent.drawContent() }
            if (!recorded) recorded = true
            val p = particles
            // How far the amount has gone: an arrival is a departure backwards.
            val gone = when (travel) {
                Travel.WAITING, Travel.GIVES_WAY -> 1f
                Travel.SENDING -> 0f
                Travel.LEAVES -> settledAfter(time.value * FLIGHT_MS, RISE_MS.toFloat(), FLIGHT_MS.toFloat())
                Travel.ARRIVES -> 1f - time.value
                Travel.MELTS -> if (waited > 0f) 1f else 0f
            }
            val melting = if (travel == Travel.MELTS) max(0f, time.value * (lastWay() + MELT_MS) - lastWay()) else 0f
            val sinceLast = lastAt?.let { (clock - it).toFloat() } ?: 0f
            if (!hurried && waited == 0f && p != null && (travel == Travel.LEAVES || travel == Travel.ARRIVES)) {
                drawCrossing(time.value * FLIGHT_MS, top, screenWidth, light)
            }
            // What is still to come, or has left while paying, unfilled.
            val unfilled = if (paying > 0f) smooth(paying / 400f) * (1f - smooth(gone / 0.7f)) else if (gone > 0f) smooth(waited / 400f) else 0f
            if (p != null && unfilled > 0f) {
                ghost.alpha = GHOST * unfilled * fade.value * (1f - smooth(melting / 600f))
                ghost.record { drawLayer(text) }
                drawLayer(ghost)
            }
            val emptied = p?.emptied(emptiedAfter(paying)) ?: 0f
            if (gone <= 0f && (p == null || paying == 0f && travel != Travel.MELTS)) {
                drawLayer(text)
            } else if (p != null && (gone < 1f || waited > 0f)) {
                // Waiting fills it from the bottom up to this row; the rest comes once it is paid.
                val filled = p.front(filledAfter(waited))
                // The digits stay sharp where nothing has left them yet; melting ones are all grains.
                worn.alpha = fade.value * (1f - smooth(melting / 250f))
                worn.compositingStrategy = CompositingStrategy.Offscreen
                worn.record {
                    drawLayer(text)
                    fun fadeIn(from: Float, to: Float) =
                        drawRect(Brush.verticalGradient(0f to Color.Transparent, 1f to Color.Black, startY = from, endY = to), blendMode = BlendMode.DstIn)
                    val (from, to) = p.wearing(gone, filled, emptied)
                    fadeIn(from, to)
                    if (paying > 0f) fadeIn(emptied - 3 * density, emptied)
                }
                drawLayer(worn)
                p.drawFlight(this, gone, top, filled, emptied)
                if (waited > 0f) {
                    val since = if (travel == Travel.MELTS) sinceLast / FALL_MS else time.value / Particles.FLIGHT
                    p.drawFalling(this, falling, since, top, filled, smooth(waited / 6000f))
                }
                if (melting > 0f) p.drawMelting(this, melting / MELT_MS, if (waited > 0f) filled else emptied)
            }
            if (p != null && waited == 0f && (travel == Travel.SENDING || travel == Travel.LEAVES || travel == Travel.MELTS)) {
                p.drawRising(this, lastAt ?: clock, sinceLast, top, emptied, rising.value * (1f - smooth(gone / 0.3f)))
            }
        },
    ) { content() }
}

/** How much of an amount is filled after waiting for `ms`: ever slower, and never half of it. */
internal fun filledAfter(ms: Float): Float = 0.45f * (1f - exp(-max(0f, ms - 1500f) / 6000f))

/** How much of an amount has left after paying for `ms`: ever slower, and never half of it. */
internal fun emptiedAfter(ms: Float): Float = 0.45f * (1f - exp(-max(0f, ms - 500f) / 4000f))

/**
 * How much of the rest has moved `ms` after the payment settled, if it is all to be over after
 * `total`. The grains first go as fast as before (one's way took `before` ms), then ever faster,
 * and at an even speed once they have sped up.
 */
internal fun settledAfter(ms: Float, before: Float = FALL_MS, total: Float = SETTLE_MS.toFloat()): Float {
    // How long the whole would take at the speed of before.
    val whole = before / Particles.FLIGHT
    val fastest = (whole - SPEED_UP_MS / 2) / (total - SPEED_UP_MS / 2)
    val x = (ms / SPEED_UP_MS).coerceIn(0f, 1f)
    // The speed goes from 1 to `fastest` as smooth(x) does; this is the way covered.
    val way = ms + (fastest - 1) * (SPEED_UP_MS * (x * x * x - x * x * x * x / 2) + max(0f, ms - SPEED_UP_MS))
    return (way / whole).coerceIn(0f, 1f)
}

/** What else changes how an amount is written. */
@Composable
private fun rememberWriting(): Any {
    val bip177 by Units.bip177.collectAsState()
    val currency by Fiat.currency.collectAsState()
    return Pair(bip177, currency)
}

private fun smooth(x: Float): Float = x.coerceIn(0f, 1f).let { it * it * (3 - 2 * it) }

/** The light at the top edge when two phones tap, on both of them, whatever screen they show. */
object TapLight {
    private val lit = MutableStateFlow(false)

    /** False while the last one still shows: a phone held there is often read several times. */
    fun flash(): Boolean = lit.compareAndSet(expect = false, update = true)

    /** Drawn over the whole app. */
    @Composable
    fun Overlay() {
        val ctx = LocalContext.current
        val time = remember { Animatable(0f) }
        val color = crossingColor()
        LaunchedEffect(Unit) {
            lit.filter { it }.collect {
                try {
                    if (animationsEnabled(ctx)) {
                        time.snapTo(0f)
                        time.animateTo(1f, tween(GLOW_MS.toInt(), easing = LinearEasing))
                    } else {
                        delay(GLOW_MS.toLong())
                    }
                } finally {
                    lit.value = false
                }
            }
        }
        Canvas(Modifier.fillMaxSize()) {
            if (time.value > 0f && time.value < 1f) drawCrossing(time.value * GLOW_MS, 0f, size.width, color)
        }
    }
}

@Composable
private fun crossingColor() = if (Appearance.isDark()) Color.White else Teal

/** The light at the middle of the top edge as the money crosses it: a glow and a spreading ring. */
private fun DrawScope.drawCrossing(ms: Float, top: Float, screenWidth: Float, color: Color) {
    // A gradient needs a size.
    if (screenWidth <= 0f) return
    val center = Offset(size.width / 2, -top)
    val glow = smooth(ms / 250f) * (1f - smooth((ms - 250f) / (GLOW_MS - 250f)))
    if (glow > 0f) {
        val radius = screenWidth * 0.75f
        val brush = Brush.radialGradient(
            0f to color.copy(alpha = 0.5f * glow), 0.35f to color.copy(alpha = 0.16f * glow), 1f to Color.Transparent,
            center = center, radius = radius,
        )
        drawCircle(brush, radius, center)
    }
    val spread = ms / RING_MS
    if (spread > 0f && spread < 1f) {
        val radius = screenWidth * (0.1f + 0.9f * (1f - (1f - spread).pow(2)))
        val ring = color.copy(alpha = 0.4f * (1f - smooth(spread)))
        val brush = Brush.radialGradient(
            0.72f to Color.Transparent, 0.94f to ring, 1f to Color.Transparent,
            center = center, radius = radius,
        )
        drawCircle(brush, radius, center)
    }
}

/** The grains a picture is made of, each with its own way over the top edge. */
internal class Particles private constructor(
    private val width: Float,
    private val density: Float,
    private val step: Float,
    /** Sorted by row, from the top. */
    private val homeX: FloatArray,
    private val homeY: FloatArray,
    /** Index into [palette]. */
    private val color: IntArray,
    private val opacity: FloatArray,
    private val palette: List<Color>,
) {
    val count get() = homeX.size

    private val first = homeY.minOrNull() ?: 0f

    /** Just below the last row. */
    private val bottom = (homeY.maxOrNull() ?: 0f) + step
    private val random = Random(21)
    private val jitter = FloatArray(count) { random.nextFloat() }
    private val phase = FloatArray(count) { random.nextFloat() * 2 * PI.toFloat() }

    /** How long the wallet has been paying this, for the next screen to go on from there. */
    var paidFor = 0f

    // The grains that rise while paying or fall while waiting, one after the other in each place.
    private val places = if (count == 0) 0 else PLACES
    private val placePhase = FloatArray(places) { random.nextFloat() }

    /** Which grain is on its way in each place, and the how manieth that is. */
    private val movesAs = IntArray(places)
    private val nthMove = LongArray(places) { -1 }

    // Reused from frame to frame.
    private val x = FloatArray(max(count, places))
    private val y = FloatArray(x.size)
    private val bucket = IntArray(x.size)

    /** When a grain leaves, as a part of the whole: the top rows first, a little unevenly. */
    private fun start(i: Int, filled: Float, emptied: Float) =
        LEAVING * (EVEN * (homeY[i] - emptied) / (filled - emptied) + (1 - EVEN) * jitter[i])

    /** The row above which nothing is filled yet when this `part` (0..1) of the grains is in place. */
    fun front(part: Float): Float {
        val missing = (count * (1 - part)).toInt()
        return if (missing >= count) bottom else homeY[missing]
    }

    /** The row above which nothing is left when this `part` (0..1) of the grains has gone. */
    fun emptied(part: Float): Float = if (count == 0) 0f else homeY[(count * part).toInt().coerceAtMost(count - 1)]

    /**
     * The rows being worn away when `gone` (0..1) is: above the first none is left, below the
     * second all. Rows from `filled` down never go, those above `emptied` went before.
     */
    fun wearing(gone: Float, filled: Float = bottom, emptied: Float = first): Pair<Float, Float> {
        fun y(row: Float) = emptied + row * (filled - emptied)
        val at = gone / LEAVING
        return minOf(y((at - (1 - EVEN)) / EVEN), filled) to minOf(y(at / EVEN), filled + 3 * density)
    }

    /**
     * The grains that have left when `gone` (0: none, 1: all past the edge), with where they are
     * relative to the amount, whose own top is `top` below the screen's edge. Those from the row
     * `filled` down stay, those above `emptied` went before.
     */
    inline fun inFlight(
        gone: Float,
        top: Float,
        filled: Float = bottom,
        emptied: Float = first,
        use: (i: Int, x: Float, y: Float, opacity: Float) -> Unit,
    ) {
        for (i in 0 until count) {
            if (homeY[i] >= filled) break
            if (homeY[i] < emptied) continue
            val u = ((gone - start(i, filled, emptied)) / (1 - LEAVING)).coerceAtMost(1f)
            if (u <= 0f) continue
            use(i, pathX(i, u), pathY(i, u, top), opacity[i] * (1 - 0.5f * jitter[i] * smooth(u * 3)))
        }
    }

    // Straight up, as in a draught: only a slight sway, and the columns draw together a little.
    private fun pathX(i: Int, u: Float): Float {
        val center = width / 2
        return center + (homeX[i] - center) * (1 - 0.16f * u * u) + sin(phase[i] + 5f * u) * 5 * density * smooth(u * 2) * jitter[i]
    }

    // Past the edge at the end, so that none is seen to stop.
    private fun pathY(i: Int, u: Float, top: Float) = homeY[i] - (homeY[i] + top + 12 * density) * u.pow(1.35f + 0.9f * jitter[i])

    fun drawFlight(scope: DrawScope, gone: Float, top: Float, filled: Float, emptied: Float) {
        var n = 0
        inFlight(gone, top, filled, emptied) { i, px, py, o -> put(n++, i, px, py, o) }
        draw(scope, n)
    }

    /**
     * The stream that rises from the row `emptied` while paying, at `ms` on a running clock. Once
     * that has stopped, those on their way go on, `since` ms by now, and no new ones follow.
     */
    fun drawRising(scope: DrawScope, ms: Long, since: Float, top: Float, emptied: Float, strength: Float) {
        if (strength <= 0f) return
        var n = 0
        for (r in 0 until places) {
            val at = (ms % RISE_MS) / RISE_MS.toFloat() + placePhase[r]
            val nth = ms / RISE_MS + at.toLong()
            val u = at % 1f + since / RISE_MS
            if (u >= 1f) continue
            if (nthMove[r] != nth) {
                nthMove[r] = nth
                movesAs[r] = leaving(emptied)
            }
            val i = movesAs[r]
            put(n++, i, pathX(i, u), pathY(i, u, top), strength * smooth(u * 12) * (0.35f + 0.65f * jitter[i]) * opacity[i])
        }
        draw(scope, n)
    }

    /**
     * What is in the digits from the row `edge` down, melting to the ground right below them when
     * `t` (0..1) of the time is over: it drips from the bottom first, in some columns sooner than
     * in others, runs into a puddle and dries up.
     */
    inline fun melting(t: Float, edge: Float, use: (i: Int, x: Float, y: Float, opacity: Float) -> Unit) {
        val dried = smooth((t - 0.78f) / 0.22f)
        for (i in 0 until count) {
            if (homeY[i] < edge) continue
            val column = homeX[i] / density
            val drip = 0.5f + 0.25f * (sin(column / 4.1f) + sin(column / 9.7f + 1.3f))
            val start = 0.04f + 0.2f * (bottom - homeY[i]) / (bottom - first) + 0.14f * drip + 0.04f * jitter[i]
            val u = ((t - start) / 0.34f).coerceIn(0f, 1f)
            // Slow to let go, then faster; on the ground it runs to the sides.
            val ran = smooth((t - start - 0.24f) / 0.4f)
            val ground = bottom + (GROUND - PUDDLE * wobble(i) * (1 - 0.6f * dried)) * density
            val center = width / 2
            use(
                i,
                homeX[i] + ran * ((homeX[i] - center) * 0.14f + (jitter[i] - 0.5f) * 22 * density),
                homeY[i] + (ground - homeY[i]) * u * u,
                opacity[i] * (1 - dried),
            )
        }
    }

    /** A second chance value of a grain (0..1), apart from its [jitter]. */
    private fun wobble(i: Int) = phase[i] / (2 * PI.toFloat())

    fun drawMelting(scope: DrawScope, t: Float, edge: Float) {
        var n = 0
        melting(t, edge) { i, px, py, o -> put(n++, i, px, py, o) }
        draw(scope, n)
    }

    /**
     * Grains that fall onto the row being filled while the payment is awaited, after `waited`
     * falls' time. `share` (0..1) of them: first a few, then more. Those on their way when it
     * settles still land, in the `settling` falls' time since; no new ones follow.
     */
    fun drawFalling(scope: DrawScope, waited: Float, settling: Float, top: Float, filled: Float, share: Float) {
        if (count == 0) return
        var n = 0
        for (r in 0 until (places * (0.2f + 0.8f * share)).toInt()) {
            val at = waited + settling + placePhase[r]
            // Those on their way when the waiting begins are left out: the first come from the edge.
            if (at < 1f) continue
            val nth = floor(at).toLong()
            if (nth > floor(waited + placePhase[r])) continue
            if (nthMove[r] != nth) {
                nthMove[r] = nth
                movesAs[r] = landing(filled)
            }
            val i = movesAs[r]
            val u = 1f - (at - nth)
            put(n++, i, pathX(i, u), pathY(i, u, top), (0.45f + 0.55f * jitter[i]) * opacity[i])
        }
        draw(scope, n)
    }

    /** A grain in the lowest rows that are not filled yet. */
    fun landing(filled: Float): Int {
        val end = homeY.indexOfFirst { it >= filled }.let { if (it < 0) count else it }.coerceAtLeast(1)
        return random.nextInt(max(0, end - near), end)
    }

    /** A grain in the highest rows that are not emptied yet. */
    fun leaving(emptied: Float): Int {
        val from = homeY.indexOfFirst { it >= emptied }.let { if (it < 0) count - 1 else it }
        return random.nextInt(from, minOf(count, from + near))
    }

    /** How many grains are close enough to the row being filled or emptied to be the next. */
    private val near get() = max(60, count / 12)

    fun rowOf(i: Int) = homeY[i]

    private fun put(n: Int, i: Int, px: Float, py: Float, opacity: Float) {
        x[n] = px
        y[n] = py
        val shade = ceil(opacity * SHADES).toInt().coerceAtMost(SHADES)
        bucket[n] = if (shade <= 0) -1 else color[i] * SHADES + shade - 1
    }

    /** Grains of one color and opacity are drawn together: thousands of single ones are slow. */
    private fun draw(scope: DrawScope, n: Int) {
        val sizes = IntArray(palette.size * SHADES)
        // Below 0: not visible.
        for (i in 0 until n) if (bucket[i] >= 0) sizes[bucket[i]]++
        val points = Array(sizes.size) { FloatArray(sizes[it] * 2) }
        val filled = IntArray(sizes.size)
        for (i in 0 until n) {
            val b = bucket[i]
            if (b < 0) continue
            points[b][filled[b]++] = x[i]
            points[b][filled[b]++] = y[i]
        }
        val paint = Paint().apply {
            strokeCap = StrokeCap.Round
            // In big digits they are further apart: together they still look whole.
            strokeWidth = max(1.5f * density, 1.2f * step)
            isAntiAlias = true
        }
        scope.drawIntoCanvas { canvas ->
            for (b in points.indices) {
                if (points[b].isEmpty()) continue
                paint.color = palette[b / SHADES].copy(alpha = (b % SHADES + 1f) / SHADES)
                canvas.drawRawPoints(PointMode.Points, points[b], paint)
            }
        }
    }

    /** Keeps this for the next screen that shows the same amount. */
    fun keep(look: Any) {
        kept = look to this
    }

    companion object {
        private const val SHADES = 8
        private const val MAX_COLORS = 6

        /** The part of the time in which grains leave; the rest is the last one's flight. */
        private const val LEAVING = 0.62f

        /** The part of the time one grain's flight takes. */
        const val FLIGHT = 1 - LEAVING

        /** How much of when a grain leaves is decided by its row; the rest is chance. */
        private const val EVEN = 0.72f

        private const val PLACES = 700

        /** Where what melts ends up, in dp below the digits, and how deep the puddle is. */
        private const val GROUND = 16f
        private const val PUDDLE = 5f

        private var kept: Pair<Any, Particles>? = null

        fun kept(look: Any): Particles? = kept?.takeIf { it.first == look }?.second

        /** The grains of a picture's visible pixels. */
        fun of(width: Int, height: Int, density: Float, pixel: (x: Int, y: Int) -> Color): Particles {
            val visible = (0 until height).sumOf { py -> (0 until width).count { pixel(it, py).alpha > 0.3f } }
            val step = max(ceil(density).toInt(), ceil(sqrt(visible.toFloat() / MAX_PARTICLES)).toInt()).coerceAtLeast(1)
            val found = ArrayList<Offset>()
            val colors = ArrayList<Int>()
            val opacities = ArrayList<Float>()
            val palette = ArrayList<Color>()
            for (py in step / 2 until height step step) for (px in step / 2 until width step step) {
                val c = pixel(px, py)
                if (c.alpha <= 0.3f) continue
                found += Offset(px + 0.5f, py + 0.5f)
                opacities += c.alpha
                // A text has few colors; the softened pixels of its edges differ a little.
                val solid = c.copy(alpha = 1f)
                var index = palette.indexOfFirst { near(it, solid) }
                if (index < 0 && palette.size < MAX_COLORS) index = palette.size.also { palette += solid }
                colors += max(index, 0)
            }
            return Particles(
                width.toFloat(), density, step.toFloat(),
                FloatArray(found.size) { found[it].x }, FloatArray(found.size) { found[it].y },
                colors.toIntArray(), opacities.toFloatArray(), palette,
            )
        }

        private fun near(a: Color, b: Color): Boolean {
            val x = a.toArgb()
            val y = b.toArgb()
            return listOf(16, 8, 0).all { abs((x shr it and 0xff) - (y shr it and 0xff)) < 24 }
        }
    }
}
