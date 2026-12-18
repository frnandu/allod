package net.allod.wallet.ui

import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.foundation.layout.heightIn
import kotlinx.coroutines.flow.first
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import net.allod.wallet.Context
import net.allod.wallet.prefs
import net.allod.wallet.resources.Res
import net.allod.wallet.resources.ibm_plex_mono
import net.allod.wallet.resources.ic_launcher_foreground
import net.allod.wallet.resources.manrope
import kotlin.math.roundToLong
import kotlinx.coroutines.launch
import net.allod.wallet.Fiat
import net.allod.wallet.Units

/** Colors outside Material's scheme, in a light and a dark version. */
data class Tones(
    val teal: Color,
    val positive: Color,
    val danger: Color,
    val warn: Color,
    val positiveBg: Color,
    val dangerBg: Color,
    val warnBg: Color,
    val accentBg: Color,
)

private val LightTones = Tones(
    teal = Color(0xFF007B76), positive = Color(0xFF15803D), danger = Color(0xFFD92D20), warn = Color(0xFFB45309),
    positiveBg = Color(0xFFDCF3E5), dangerBg = Color(0xFFFDECEA), warnBg = Color(0xFFFFF4E0), accentBg = Color(0xFFE3F4F1),
)

private val DarkTones = Tones(
    teal = Color(0xFF4FBDB5), positive = Color(0xFF4ADE80), danger = Color(0xFFFF6B5E), warn = Color(0xFFFBBF24),
    positiveBg = Color(0xFF14301F), dangerBg = Color(0xFF3A1715), warnBg = Color(0xFF3A2A0E), accentBg = Color(0xFF113532),
)

val LocalTones = androidx.compose.runtime.staticCompositionLocalOf { LightTones }

val Teal: Color @Composable @androidx.compose.runtime.ReadOnlyComposable get() = LocalTones.current.teal
val Positive: Color @Composable @androidx.compose.runtime.ReadOnlyComposable get() = LocalTones.current.positive
val Danger: Color @Composable @androidx.compose.runtime.ReadOnlyComposable get() = LocalTones.current.danger
val Tint: Tones @Composable @androidx.compose.runtime.ReadOnlyComposable get() = LocalTones.current

/** Light, dark, or as Android is set (the default). Settings → Display → Theme. */
object Appearance {
    enum class Mode { SYSTEM, LIGHT, DARK }

    val mode = kotlinx.coroutines.flow.MutableStateFlow(Mode.SYSTEM)

    fun load(ctx: Context) {
        val v = ctx.prefs("settings").getString("theme", null)
        mode.value = runCatching { Mode.valueOf(v!!) }.getOrDefault(Mode.SYSTEM)
    }

    fun set(ctx: Context, m: Mode) {
        mode.value = m
        ctx.prefs("settings").edit().putString("theme", m.name).apply()
    }

    @Composable
    fun isDark(): Boolean {
        val m by mode.collectAsState()
        return when (m) {
            Mode.SYSTEM -> androidx.compose.foundation.isSystemInDarkTheme()
            Mode.LIGHT -> false
            Mode.DARK -> true
        }
    }
}

private val AllodColors = lightColorScheme(
    primary = LightTones.teal,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFD5EEEC),
    onPrimaryContainer = Color(0xFF00403D),
    secondary = Color(0xFF3F5C5A),
    secondaryContainer = Color(0xFFE6EEED),
    onSecondaryContainer = Color(0xFF12201F),
    background = Color(0xFFF6F7F8),
    onBackground = Color(0xFF12161A),
    surface = Color(0xFFF6F7F8),
    onSurface = Color(0xFF12161A),
    surfaceVariant = Color(0xFFEEF1F3),
    onSurfaceVariant = Color(0xFF5C6670),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color.White,
    surfaceContainer = Color.White,
    surfaceContainerHigh = Color(0xFFF0F2F4),
    surfaceContainerHighest = Color(0xFFE8EBEE),
    outline = Color(0xFFC9CFD5),
    outlineVariant = Color(0xFFDFE3E7),
    error = LightTones.danger,
)

private val AllodDarkColors = androidx.compose.material3.darkColorScheme(
    primary = DarkTones.teal,
    onPrimary = Color(0xFF00201E),
    primaryContainer = Color(0xFF00504C),
    onPrimaryContainer = Color(0xFFB6ECE7),
    secondary = Color(0xFFB1CCC9),
    secondaryContainer = Color(0xFF2A3B3A),
    onSecondaryContainer = Color(0xFFDCE9E7),
    background = Color(0xFF0E1214),
    onBackground = Color(0xFFE3E7EA),
    surface = Color(0xFF0E1214),
    onSurface = Color(0xFFE3E7EA),
    surfaceVariant = Color(0xFF20262B),
    onSurfaceVariant = Color(0xFFA3ADB6),
    surfaceContainerLowest = Color(0xFF0A0D0F),
    surfaceContainerLow = Color(0xFF161B1F),
    surfaceContainer = Color(0xFF1A2025),
    surfaceContainerHigh = Color(0xFF232A30),
    surfaceContainerHighest = Color(0xFF2C343B),
    outline = Color(0xFF4A545D),
    outlineVariant = Color(0xFF2E363D),
    error = DarkTones.danger,
)

/**
 * Fonts (SIL Open Font License, texts in assets/licenses): Manrope for everything, from the
 * balance to body text (a variable font with ₿ and same-width digits, subset to Latin,
 * punctuation, currency and arrows), and IBM Plex Mono for invoices, keys and other codes.
 */
@OptIn(androidx.compose.ui.text.ExperimentalTextApi::class)
@Composable
private fun variable(res: org.jetbrains.compose.resources.FontResource, weight: Int) = org.jetbrains.compose.resources.Font(
    res,
    FontWeight(weight),
    variationSettings = androidx.compose.ui.text.font.FontVariation.Settings(androidx.compose.ui.text.font.FontVariation.weight(weight)),
)

val AppFont: androidx.compose.ui.text.font.FontFamily
    @Composable get() = androidx.compose.ui.text.font.FontFamily(listOf(400, 500, 600, 700, 800).map { variable(Res.font.manrope, it) })
val Mono: androidx.compose.ui.text.font.FontFamily
    @Composable get() = androidx.compose.ui.text.font.FontFamily(org.jetbrains.compose.resources.Font(Res.font.ibm_plex_mono))

@Composable
private fun allodType(): androidx.compose.material3.Typography {
    val appFont = AppFont
    val base = androidx.compose.material3.Typography()
    // Amounts change in place: same-width digits keep them from jumping.
    fun display(t: androidx.compose.ui.text.TextStyle) = t.copy(fontFamily = appFont, fontWeight = FontWeight.Bold, letterSpacing = (-1).sp, fontFeatureSettings = "tnum")
    fun heading(t: androidx.compose.ui.text.TextStyle) = t.copy(fontFamily = appFont, fontWeight = FontWeight.Bold, letterSpacing = (-0.3).sp)
    fun text(t: androidx.compose.ui.text.TextStyle) = t.copy(fontFamily = appFont)
    return base.copy(
        displayLarge = display(base.displayLarge),
        displayMedium = display(base.displayMedium),
        displaySmall = display(base.displaySmall),
        headlineLarge = heading(base.headlineLarge),
        headlineMedium = heading(base.headlineMedium),
        headlineSmall = heading(base.headlineSmall),
        titleLarge = heading(base.titleLarge),
        titleMedium = text(base.titleMedium).copy(fontWeight = FontWeight.SemiBold),
        titleSmall = text(base.titleSmall).copy(fontWeight = FontWeight.SemiBold),
        bodyLarge = text(base.bodyLarge),
        bodyMedium = text(base.bodyMedium),
        bodySmall = text(base.bodySmall),
        labelLarge = text(base.labelLarge).copy(fontWeight = FontWeight.SemiBold),
        labelMedium = text(base.labelMedium).copy(fontWeight = FontWeight.Medium),
        labelSmall = text(base.labelSmall).copy(fontWeight = FontWeight.Medium),
    )
}

@Composable
fun AllodTheme(content: @Composable () -> Unit) {
    val dark = Appearance.isDark()
    androidx.compose.runtime.CompositionLocalProvider(LocalTones provides if (dark) DarkTones else LightTones) {
        MaterialTheme(colorScheme = if (dark) AllodDarkColors else AllodColors, typography = allodType(), content = content)
    }
}

/** Material icons that are not in material-icons-core (paths from Material Icons, Apache 2.0). */
object AppIcons {
    private fun icon(name: String, path: String) = ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f)
        .addPath(addPathNodes(path), fill = SolidColor(Color.Black))
        .build()

    val CloudOff by lazy {
        icon("cloud_off", "M19.35,10.04C18.67,6.59 15.64,4 12,4c-1.48,0 -2.85,0.43 -4.01,1.17l1.46,1.46C10.21,6.23 11.08,6 12,6c3.04,0 5.5,2.46 5.5,5.5v0.5H19c1.66,0 3,1.34 3,3 0,1.13 -0.64,2.11 -1.56,2.62l1.45,1.45C23.16,18.16 24,16.68 24,15c0,-2.64 -2.05,-4.78 -4.65,-4.96zM3,5.27l2.75,2.74C2.56,8.15 0,10.77 0,14c0,3.31 2.69,6 6,6h11.73l2,2L21,20.73 4.27,4 3,5.27zM7.73,10l8,8H6c-2.21,0 -4,-1.79 -4,-4s1.79,-4 4,-4h1.73z")
    }
    val History by lazy {
        icon("history", "M13,3c-4.97,0 -9,4.03 -9,9L1,12l3.89,3.89 0.07,0.14L9,12L6,12c0,-3.87 3.13,-7 7,-7s7,3.13 7,7 -3.13,7 -7,7c-1.93,0 -3.68,-0.79 -4.94,-2.06l-1.42,1.42C8.27,19.99 10.51,21 13,21c4.97,0 9,-4.03 9,-9s-4.03,-9 -9,-9zM12,8v5l4.28,2.54 0.72,-1.21 -3.5,-2.08L13.5,8L12,8z")
    }
    val QrScan by lazy {
        icon("qr_scan", "M9.5,6.5v3h-3v-3H9.5M11,5H5v6h6V5L11,5zM9.5,14.5v3h-3v-3H9.5M11,13H5v6h6V13L11,13zM17.5,6.5v3h-3v-3H17.5M19,5h-6v6h6V5L19,5zM13,13h1.5v1.5H13V13zM14.5,14.5H16V16h-1.5V14.5zM16,13h1.5v1.5H16V13zM13,16h1.5v1.5H13V16zM14.5,17.5H16V19h-1.5V17.5zM16,16h1.5v1.5H16V16zM17.5,14.5H19V16h-1.5V14.5zM17.5,17.5H19V19h-1.5V17.5zM22,7h-2V4h-3V2h5V7zM22,22v-5h-2v3h-3v2H22zM2,22h5v-2H4v-3H2V22zM2,2v5h2V4h3V2H2z")
    }
    val ArrowUp by lazy { icon("arrow_up", "M4,12l1.41,1.41L11,7.83V20h2V7.83l5.58,5.59L20,12l-8,-8 -8,8z") }
    val ArrowDown by lazy { icon("arrow_down", "M20,12l-1.41,-1.41L13,16.17V4h-2v12.17l-5.58,-5.59L4,12l8,8 8,-8z") }
    val Copy by lazy {
        icon("copy", "M16,1L4,1c-1.1,0 -2,0.9 -2,2v14h2L4,3h12L16,1zM19,5L8,5c-1.1,0 -2,0.9 -2,2v14c0,1.1 0.9,2 2,2h11c1.1,0 2,-0.9 2,-2L21,7c0,-1.1 -0.9,-2 -2,-2zM19,21L8,21L8,7h11v14z")
    }
    val Paste by lazy {
        icon("paste", "M19,2h-4.18C14.4,0.84 13.3,0 12,0c-1.3,0 -2.4,0.84 -2.82,2L5,2c-1.1,0 -2,0.9 -2,2v16c0,1.1 0.9,2 2,2h14c1.1,0 2,-0.9 2,-2L21,4c0,-1.1 -0.9,-2 -2,-2zM12,2c0.55,0 1,0.45 1,1s-0.45,1 -1,1 -1,-0.45 -1,-1 0.45,-1 1,-1zM19,20L5,20L5,4h2v3h10L17,4h2v16z")
    }
    val Image by lazy {
        icon("image", "M21,19V5c0,-1.1 -0.9,-2 -2,-2H5c-1.1,0 -2,0.9 -2,2v14c0,1.1 0.9,2 2,2h14c1.1,0 2,-0.9 2,-2zM8.5,13.5l2.5,3.01L14.5,12l4.5,6H5l3.5,-4.5z")
    }
    val Keyboard by lazy {
        icon("keyboard", "M20,5L4,5c-1.1,0 -1.99,0.9 -1.99,2L2,17c0,1.1 0.9,2 2,2h16c1.1,0 2,-0.9 2,-2L22,7c0,-1.1 -0.9,-2 -2,-2zM11,8h2v2h-2L11,8zM11,11h2v2h-2v-2zM8,8h2v2L8,10L8,8zM8,11h2v2L8,13v-2zM7,13L5,13v-2h2v2zM7,10L5,10L5,8h2v2zM16,17L8,17v-2h8v2zM16,13h-2v-2h2v2zM16,10h-2L14,8h2v2zM19,13h-2v-2h2v2zM19,10h-2L17,8h2v2z")
    }
    val Flash by lazy {
        icon("flash", "M7,2v11h3v9l7,-12h-4l4,-8z")
    }
    val Wallet by lazy {
        icon("wallet", "M21,18v1c0,1.1 -0.9,2 -2,2H5c-1.11,0 -2,-0.9 -2,-2V5c0,-1.1 0.89,-2 2,-2h14c1.1,0 2,0.9 2,2v1h-9c-1.11,0 -2,0.9 -2,2v8c0,1.1 0.89,2 2,2h9zM12,16h10V8H12v8zM16,13.5c-0.83,0 -1.5,-0.67 -1.5,-1.5s0.67,-1.5 1.5,-1.5 1.5,0.67 1.5,1.5 -0.67,1.5 -1.5,1.5z")
    }
    val Verified by lazy {
        icon("verified", "M12,1L3,5v6c0,5.55 3.84,10.74 9,12 5.16,-1.26 9,-6.45 9,-12L21,5l-9,-4zM10,17l-4,-4 1.41,-1.41L10,14.17l6.59,-6.59L18,9l-8,8z")
    }
    val Swap by lazy { icon("swap", "M16,17.01V10h-2v7.01h-3L15,21l4,-3.99h-3zM9,3L5,6.99h3V14h2V6.99h3L9,3z") }
    val Money by lazy {
        icon("money", "M11.8,10.9c-2.27,-0.59 -3,-1.2 -3,-2.15 0,-1.09 1.01,-1.85 2.7,-1.85 1.78,0 2.44,0.85 2.5,2.1h2.21c-0.07,-1.72 -1.12,-3.3 -3.21,-3.81V3h-3v2.16c-1.94,0.42 -3.5,1.68 -3.5,3.61 0,2.31 1.91,3.46 4.7,4.13 2.5,0.6 3,1.48 3,2.41 0,0.69 -0.49,1.79 -2.7,1.79 -2.06,0 -2.87,-0.92 -2.98,-2.1h-2.2c0.12,2.19 1.76,3.42 3.68,3.83V21h3v-2.15c1.95,-0.37 3.5,-1.5 3.5,-3.55 0,-2.84 -2.43,-3.81 -4.7,-4.4z")
    }
    val Bolt by lazy {
        icon("bolt", "M11,21h-1l1,-7H7.5c-0.88,0 -0.33,-0.75 -0.31,-0.78C8.48,10.94 10.42,7.54 13.01,3h1l-1,7h3.51c0.4,0 0.62,0.19 0.4,0.66C12.97,17.55 11,21 11,21z")
    }
}

/**
 * A sideways swipe across the content: `onLeft` when the finger moves right to left, `onRight`
 * the other way. Fires once per swipe, past 72 dp; vertical scrolling and pulling still work.
 */
@Composable
fun Modifier.swipe(onLeft: (() -> Unit)? = null, onRight: (() -> Unit)? = null): Modifier {
    // The latest callbacks, without restarting the gesture detector on every recomposition.
    val left by androidx.compose.runtime.rememberUpdatedState(onLeft)
    val right by androidx.compose.runtime.rememberUpdatedState(onRight)
    return pointerInput(Unit) {
        val threshold = 72.dp.toPx()
        var dx = 0f
        var fired = false
        detectHorizontalDragGestures(
            onDragStart = {
                dx = 0f
                fired = false
            },
            onHorizontalDrag = { change, amount ->
                dx += amount
                if (!fired) {
                    val l = left
                    val r = right
                    when {
                        dx < -threshold && l != null -> { fired = true; change.consume(); l() }
                        dx > threshold && r != null -> { fired = true; change.consume(); r() }
                    }
                }
            },
        )
    }
}

/** A screen with a top bar; `onBack` null hides the back arrow. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppScreen(
    title: String,
    onBack: (() -> Unit)?,
    actions: @Composable RowScope.() -> Unit = {},
    titleContent: (@Composable () -> Unit)? = null,
    leading: (@Composable () -> Unit)? = null,
    content: @Composable (PaddingValues) -> Unit,
) {
    Scaffold(
        contentWindowInsets = WindowInsets(0),
        topBar = {
            CenterAlignedTopAppBar(
                title = titleContent ?: { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = {
                    if (onBack != null) {
                        IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                    } else {
                        leading?.invoke()
                    }
                },
                actions = actions,
                windowInsets = WindowInsets(0),
                colors = TopAppBarDefaults.centerAlignedTopAppBarColors(containerColor = MaterialTheme.colorScheme.background),
            )
        },
        content = content,
    )
}

/** A white rounded group of rows, as in system settings. */
@Composable
fun Section(title: String? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        if (title != null) {
            Text(
                title.uppercase(),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 16.dp, bottom = 6.dp, top = 8.dp),
            )
        }
        Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainer, modifier = Modifier.fillMaxWidth()) {
            Column(content = content)
        }
    }
}

@Composable
fun SettingRow(
    title: String,
    subtitle: String? = null,
    icon: ImageVector? = null,
    divider: Boolean = false,
    /** Shown at the end of the row; a chevron by default when the row is clickable. */
    trailing: @Composable (() -> Unit)? = null,
    // Last, so a trailing lambda at the call site is the click handler.
    onClick: (() -> Unit)? = null,
) {
    if (divider) HorizontalDivider(Modifier.padding(start = if (icon != null) 56.dp else 16.dp), color = MaterialTheme.colorScheme.outlineVariant)
    Row(
        Modifier.fillMaxWidth().let { if (onClick != null) it.clickable(onClick = onClick) else it }.padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, null, tint = Teal, modifier = Modifier.size(24.dp))
            Spacer(Modifier.width(16.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            if (!subtitle.isNullOrEmpty()) {
                Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        when {
            trailing != null -> trailing()
            onClick != null -> Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** A label above a value, for details screens; tap to copy when `copy` is set. */
@Composable
fun DetailRow(label: String, value: String, copy: Boolean = false, mono: Boolean = false) {
    val ctx = net.allod.wallet.LocalContext.current
    Column(
        Modifier.fillMaxWidth().let { if (copy) it.clickable { copyText(ctx, label, value) } else it }.padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                value,
                style = if (mono) MaterialTheme.typography.bodySmall.copy(fontFamily = Mono) else MaterialTheme.typography.bodyLarge,
                modifier = Modifier.weight(1f),
                maxLines = if (mono) 3 else 6,
                overflow = TextOverflow.Ellipsis,
            )
            if (copy) Icon(AppIcons.Copy, "Copy", Modifier.padding(start = 8.dp).size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
fun QrCode(text: String, size: Dp = 260.dp) {
    val matrix = remember(text) { qrMatrix(text) }
    Box(
        Modifier.clip(RoundedCornerShape(20.dp)).background(Color.White).padding(14.dp),
        contentAlignment = Alignment.Center,
    ) {
        androidx.compose.foundation.Canvas(Modifier.size(size)) {
            val n = matrix.width
            val cell = this.size.minDimension / n
            for (y in 0 until n) for (x in 0 until n) {
                // Cells slightly overlap so no hairlines show between them.
                if (matrix[x, y]) drawRect(Color.Black, androidx.compose.ui.geometry.Offset(x * cell, y * cell), androidx.compose.ui.geometry.Size(cell + 0.5f, cell + 0.5f))
            }
        }
    }
}

/** The QR code's modules, one per cell, without a quiet zone (the white box is the margin). */
private fun qrMatrix(text: String): com.google.zxing.common.BitMatrix {
    // Upper case encodes in QR alphanumeric mode: a smaller code for bech32 strings.
    val content = if (text.startsWith("ln", ignoreCase = true) && !text.contains('@')) text.uppercase() else text
    return com.google.zxing.qrcode.QRCodeWriter().encode(content, BarcodeFormat.QR_CODE, 0, 0, mapOf(EncodeHintType.MARGIN to 0))
}

/** A big centered amount: "21,000 sats" or "₿21,000" (BIP-177) and, under it, its fiat value. */
@Composable
fun AmountDisplay(sats: Long, prefix: String = "", big: Boolean = true, hero: Boolean = false) {
    val currency by Fiat.currency.collectAsState()
    val rates by Fiat.rates.collectAsState()
    val bip177 by Units.bip177.collectAsState()
    val number = net.allod.wallet.Num.integer(sats)
    val numberStyle = when {
        hero -> heroStyle(number.length + if (bip177) 1 else 0)
        big -> MaterialTheme.typography.displayMedium
        else -> MaterialTheme.typography.headlineMedium
    }
    val weight = if (hero) FontWeight.ExtraBold else FontWeight.Bold
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Row(verticalAlignment = Alignment.Bottom) {
            if (bip177) {
                Text(prefix + "₿" + number, style = numberStyle, fontWeight = weight, maxLines = 1)
            } else {
                Text(prefix + number, style = numberStyle, fontWeight = weight, maxLines = 1)
                Text(
                    " sats",
                    style = if (big) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(bottom = if (hero) 12.dp else if (big) 8.dp else 4.dp),
                )
            }
        }
        val fiat = remember(sats, currency, rates) { Fiat.formatSats(sats) }
        if (fiat != null) Text(fiat, style = if (hero) heroSecondStyle() else MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The Home balance: as big as fits, smaller for long numbers so it stays on one line. */
@Composable
fun heroStyle(chars: Int): androidx.compose.ui.text.TextStyle =
    MaterialTheme.typography.displayLarge.copy(
        fontSize = when {
            chars <= 7 -> 64.sp
            chars <= 9 -> 56.sp
            chars <= 11 -> 48.sp
            else -> 40.sp
        },
        lineHeight = 72.sp,
    )

/** The line under the Home balance (its fiat value, or sats in the fiat view). */
@Composable
fun heroSecondStyle(): androidx.compose.ui.text.TextStyle =
    MaterialTheme.typography.titleLarge.copy(fontFamily = AppFont, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)

/**
 * A few short options side by side; the chosen one is filled. Small enough for the end of a
 * detail row, or `wide`: across the screen, as its main choice.
 */
@Composable
internal fun MiniSwitch(
    options: List<String>,
    selected: Int,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    wide: Boolean = false,
    onSelect: (Int) -> Unit,
) {
    Row(
        modifier.clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(if (wide) 4.dp else 2.dp).selectableGroup(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        options.forEachIndexed { i, label ->
            val on = i == selected
            Text(
                label,
                style = if (wide) MaterialTheme.typography.labelLarge else MaterialTheme.typography.labelMedium,
                color = if (on) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                maxLines = 1,
                modifier = (if (wide) Modifier.weight(1f) else Modifier)
                    .clip(CircleShape)
                    .background(if (on) MaterialTheme.colorScheme.surfaceContainerLowest else Color.Transparent)
                    .selectable(selected = on, enabled = enabled, role = Role.RadioButton) { onSelect(i) }
                    .padding(horizontal = 10.dp, vertical = if (wide) 10.dp else 5.dp),
            )
        }
    }
}

/**
 * Amount entry in sats or in the chosen fiat currency (tap the unit to switch), with the value
 * in the other one under it. Starts in fiat when Home shows the balance in fiat, unless there is
 * an amount already: that one is exact in sats. Reports sats, or null when empty. Takes the focus and
 * opens the keyboard at once, unless it starts with an amount already or is `optional`: then it
 * waits to be tapped. `onDone`: the keyboard's Done key, with an amount entered.
 */
@Composable
fun AmountInput(
    initialSats: Long?,
    onChange: (Long?) -> Unit,
    supporting: String? = null,
    optional: Boolean = false,
    onDone: (() -> Unit)? = null,
) {
    val currency by Fiat.currency.collectAsState()
    val rates by Fiat.rates.collectAsState()
    val bip177 by Units.bip177.collectAsState()
    val fiatOk = currency != null && rates[currency] != null
    var inFiat by remember {
        mutableStateOf(initialSats == null && fiatOk && net.allod.wallet.BalanceView.mode.value == net.allod.wallet.BalanceView.Mode.FIAT)
    }
    fun atEnd(t: String) = TextFieldValue(t, TextRange(t.length))
    var field by remember { mutableStateOf(atEnd(initialSats?.toString().orEmpty())) }
    val text = field.text
    fun sats(t: String, fiat: Boolean): Long? =
        if (fiat) net.allod.wallet.Num.parseDecimal(t)?.let { Fiat.toSats(it) } else t.toLongOrNull()
    val current = sats(text, inFiat)
    val focus = remember { FocusRequester() }
    val window = LocalWindowInfo.current
    Column(Modifier.fillMaxWidth()) {
        OutlinedTextField(
            value = field,
            onValueChange = { v ->
                val sep = net.allod.wallet.Num.decimalSeparator
                fun clean(t: String) = t.filter { it.isDigit() || (inFiat && (it == '.' || it == ',' || it == sep)) }.take(15)
                val typed = clean(v.text)
                // What was dropped must not leave the cursor further on than it was typed.
                field = if (typed == v.text) v else TextFieldValue(typed, TextRange(clean(v.text.take(v.selection.end)).length))
                if (typed != text) onChange(sats(typed, inFiat))
            },
            label = { Text(if (optional) "Amount (optional)" else "Amount") },
            singleLine = true,
            textStyle = amountInputStyle(text.length),
            keyboardOptions = KeyboardOptions(keyboardType = if (inFiat) KeyboardType.Decimal else KeyboardType.Number, imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = {
                defaultKeyboardAction(ImeAction.Done)
                if ((current ?: 0) > 0) onDone?.invoke()
            }),
            trailingIcon = {
                TextButton(enabled = fiatOk, onClick = {
                    val s = current
                    inFiat = !inFiat
                    val converted = when {
                        s == null -> ""
                        inFiat -> Fiat.toFiat(s)?.let { net.allod.wallet.Num.plain(it) }.orEmpty()
                        else -> s.toString()
                    }
                    field = atEnd(converted)
                    onChange(sats(converted, inFiat))
                }) {
                    Text(if (inFiat) currency.orEmpty() else Units.name(bip177), style = MaterialTheme.typography.titleMedium)
                    if (fiatOk) Icon(AppIcons.Swap, "Switch unit", Modifier.size(18.dp))
                }
            },
            // The same height from empty to the longest amount: text engines measure an empty line
            // differently. In sp, to grow with the system's font size; the rest is padding and label.
            modifier = Modifier.fillMaxWidth().focusRequester(focus)
                .heightIn(min = with(LocalDensity.current) { 54.sp.toDp() } + 40.dp),
        )
        val other = if (inFiat) net.allod.wallet.formatSats(current ?: 0) else Fiat.formatSats(current ?: 0)?.let { "≈ $it" }
        Column(Modifier.padding(start = 16.dp, end = 16.dp, top = 4.dp)) {
            val color = MaterialTheme.colorScheme.onSurfaceVariant
            if (fiatOk && other != null && !(optional && current == null)) Text(other, style = heroSecondStyle(), color = color, maxLines = 1)
            if (supporting != null) Text(supporting, style = MaterialTheme.typography.bodySmall, color = color)
        }
    }
    // After the field: asked any earlier, it takes the focus without its label and border showing it.
    LaunchedEffect(optional) {
        if (optional || field.text.isNotEmpty()) return@LaunchedEffect
        // Android opens the keyboard only for a focused window (a sheet may still be closing).
        snapshotFlow { window.isWindowFocused }.first { it }
        focus.requestFocus()
    }
}

/** The digits being typed: as big as fits next to the unit, smaller for long amounts. */
@Composable
private fun amountInputStyle(chars: Int): androidx.compose.ui.text.TextStyle =
    MaterialTheme.typography.displayMedium.copy(
        fontSize = when {
            chars <= 7 -> 44.sp
            chars <= 9 -> 36.sp
            chars <= 11 -> 30.sp
            else -> 22.sp
        },
        lineHeight = 48.sp,
    )

@Composable
fun ErrorText(message: String?) {
    if (message.isNullOrEmpty()) return
    Surface(color = Color(0xFFFDECEA), shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth()) {
        Text(message, color = Color(0xFF8A1C12), modifier = Modifier.padding(12.dp), style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
fun CenteredColumn(padding: PaddingValues, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(padding).padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
        content = content,
    )
}

/**
 * A secret on the clipboard, cleared after a minute. Android does not let an app in the
 * background read the clipboard, so when the minute passes elsewhere the check runs again
 * when Allod comes back ([onResume]). Only our own text is cleared, never what replaced it.
 */
object SecretClip {
    private var pending: String? = null
    private var until = 0L

    fun copy(ctx: Context, label: String, text: String) {
        copyToClipboard(ctx, label, text, sensitive = true)
        pending = text
        until = System.currentTimeMillis() + 60_000
        val app = net.allod.wallet.appContext
        net.allod.wallet.Wallets.scope.launch {
            kotlinx.coroutines.delay(60_000)
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main) { clearIfDue(app) }
        }
    }

    private fun clearIfDue(ctx: Context) {
        val p = pending ?: return
        if (System.currentTimeMillis() < until) return
        val now = runCatching { clipboardText(ctx) }.getOrDefault("")
        if (now.isEmpty()) return // not readable now (in the background): try again on resume
        if (now == p) clearClipboard(ctx)
        pending = null
    }

    fun onResume(ctx: Context) = clearIfDue(ctx)
}

/** "5 min ago", "Yesterday 14:02", "3 Dec 2026". */
fun relativeTime(epochSecs: Long, now: Long = System.currentTimeMillis() / 1000): String {
    val d = now - epochSecs
    return when {
        d < 60 -> "Just now"
        d < 3600 -> "${d / 60} min ago"
        d < 86_400 -> "${d / 3600} h ago"
        d < 7 * 86_400 -> java.text.SimpleDateFormat("EEE HH:mm", java.util.Locale.getDefault()).format(java.util.Date(epochSecs * 1000))
        else -> java.text.DateFormat.getDateInstance(java.text.DateFormat.MEDIUM).format(java.util.Date(epochSecs * 1000))
    }
}

fun fullTime(epochSecs: Long): String =
    java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.MEDIUM, java.text.DateFormat.SHORT).format(java.util.Date(epochSecs * 1000))

fun msatToSats(msat: Long): Long = (msat / 1000.0).roundToLong()

/** Covers the app while it is locked; asks for the fingerprint or screen lock at once. */
@Composable
fun LockScreen() {
    val activity = net.allod.wallet.LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    fun unlock() {
        scope.launch {
            if (net.allod.wallet.AppLock.authenticate(activity, "Unlock Allod")) net.allod.wallet.AppLock.unlocked()
        }
    }
    androidx.compose.runtime.LaunchedEffect(Unit) { unlock() }
    // A Surface takes every touch, so nothing behind it can be used.
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Column(
            Modifier.fillMaxSize().padding(32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Image(org.jetbrains.compose.resources.painterResource(Res.drawable.ic_launcher_foreground), null, Modifier.size(120.dp))
            Text("Allod is locked", style = MaterialTheme.typography.headlineSmall)
            Spacer(Modifier.height(24.dp))
            GradientButton(onClick = ::unlock) { Text("Unlock") }
        }
    }
}

/** The two ends of the button gradient: teal to deep blue, brighter on dark backgrounds. */
private val GradientLight = listOf(Color(0xFF0FA39A), Color(0xFF0B6E8A))
private val GradientDark = listOf(Color(0xFF26B5A9), Color(0xFF2F6FA8))

@Composable
fun brandGradient(): androidx.compose.ui.graphics.Brush =
    androidx.compose.ui.graphics.Brush.linearGradient(if (LocalTones.current === DarkTones) GradientDark else GradientLight)

/**
 * The app's main button: a teal-to-blue gradient with white text, readable in both themes;
 * flat and muted while disabled.
 */
@Composable
fun GradientButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: androidx.compose.ui.graphics.Shape = RoundedCornerShape(16.dp),
    contentPadding: androidx.compose.foundation.layout.PaddingValues = androidx.compose.material3.ButtonDefaults.ContentPadding,
    content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
) {
    val background = if (enabled) brandGradient() else SolidColor(MaterialTheme.colorScheme.onSurface.copy(alpha = 0.12f))
    androidx.compose.material3.Button(
        onClick = onClick,
        modifier = modifier.clip(shape).background(background, shape),
        enabled = enabled,
        shape = shape,
        colors = androidx.compose.material3.ButtonDefaults.buttonColors(
            containerColor = Color.Transparent,
            contentColor = Color.White,
            disabledContainerColor = Color.Transparent,
            disabledContentColor = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f),
        ),
        contentPadding = contentPadding,
        content = content,
    )
}

/** Secondary button: a gradient outline; `contentColor` (e.g. Danger) gives a plain colored one. */
@Composable
fun GradientOutlinedButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    shape: androidx.compose.ui.graphics.Shape = RoundedCornerShape(16.dp),
    contentPadding: androidx.compose.foundation.layout.PaddingValues = androidx.compose.material3.ButtonDefaults.ContentPadding,
    contentColor: Color? = null,
    content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
) {
    val border: androidx.compose.ui.graphics.Brush = when {
        !enabled -> SolidColor(MaterialTheme.colorScheme.onSurface.copy(alpha = 0.12f))
        contentColor != null -> SolidColor(contentColor.copy(alpha = 0.6f))
        else -> brandGradient()
    }
    androidx.compose.material3.OutlinedButton(
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        shape = shape,
        border = androidx.compose.foundation.BorderStroke(1.5.dp, border),
        colors = androidx.compose.material3.ButtonDefaults.outlinedButtonColors(
            contentColor = contentColor ?: MaterialTheme.colorScheme.primary,
        ),
        contentPadding = contentPadding,
        content = content,
    )
}
