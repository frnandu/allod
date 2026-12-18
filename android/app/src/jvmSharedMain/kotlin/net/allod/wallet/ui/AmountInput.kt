package net.allod.wallet.ui

import androidx.compose.ui.draw.alpha
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.Icons
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.flow.first
import net.allod.wallet.BalanceView
import net.allod.wallet.Fiat
import net.allod.wallet.Num
import net.allod.wallet.Units
import net.allod.wallet.formatSats

/**
 * Amount entry as the big number of the screen, like Home's balance: digits grouped while typed,
 * the unit small next to them, and under them the value in the other unit (tap it to switch).
 * Starts in fiat when Home shows the balance in fiat; an amount given stays exactly that many
 * sats until it is edited, also when the unit is switched. Reports sats, or null when empty. Takes the focus and opens the keyboard at
 * once, unless it starts with an amount or is `optional`: then it is one line, "Any amount", and
 * waits to be tapped. `compact`: smaller until tapped, to leave room for a code made for it.
 * `onDone`: the keyboard's Done key, with an amount entered. `onFiat`: the amount as it is
 * written here in fiat, or null when it is in sats.
 */
@Composable
fun AmountInput(
    initialSats: Long?,
    onChange: (Long?) -> Unit,
    supporting: String? = null,
    optional: Boolean = false,
    compact: Boolean = false,
    onDone: (() -> Unit)? = null,
    onFiat: ((String?) -> Unit)? = null,
) {
    val currency by Fiat.currency.collectAsState()
    val rates by Fiat.rates.collectAsState()
    val bip177 by Units.bip177.collectAsState()
    val fiatOk = currency != null && rates[currency] != null
    var inFiat by remember { mutableStateOf(fiatOk && BalanceView.mode.value == BalanceView.Mode.FIAT && (initialSats == null || BalanceView.fiat(initialSats) != null)) }
    fun atEnd(t: String) = TextFieldValue(t, TextRange(t.length))
    fun written(sats: Long?): String = when {
        sats == null -> ""
        inFiat -> Fiat.toFiat(sats)?.let { Num.editable(it, Fiat.decimals(currency.orEmpty())) }.orEmpty()
        else -> sats.toString()
    }
    var field by remember { mutableStateOf(atEnd(written(initialSats))) }
    var focused by remember { mutableStateOf(false) }
    val decimals = if (inFiat) Fiat.decimals(currency.orEmpty()) else 0
    // What was reported, which a new exchange rate does not change.
    var current by remember { mutableStateOf(initialSats) }
    fun reportFiat() = onFiat?.invoke(if (inFiat) Num.parseDecimal(field.text)?.let { Fiat.format(it, currency.orEmpty()) } else null)
    LaunchedEffect(Unit) { reportFiat() }
    val any = optional && field.text.isEmpty() && !focused
    val small = compact && !focused
    val focus = remember { FocusRequester() }
    val window = LocalWindowInfo.current
    val muted = MaterialTheme.colorScheme.onSurfaceVariant

    val (before, after) = when {
        inFiat -> Fiat.affixes(currency.orEmpty())
        bip177 -> "₿" to ""
        else -> "" to " sats"
    }
    fun shown(text: String, size: Float): TransformedText = amountText(text, before, after, muted, size)

    Column(Modifier.fillMaxWidth().animateContentSize(), horizontalAlignment = Alignment.CenterHorizontally) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val lineHeight = if (small) 48.sp else 76.sp
            val style = MaterialTheme.typography.displayLarge.copy(
                color = MaterialTheme.colorScheme.onSurface,
                fontWeight = FontWeight.ExtraBold,
                textAlign = TextAlign.Center,
                // Close together: the theme's equally wide digits leave gaps around a big 1.
                fontFeatureSettings = "pnum",
                lineHeight = lineHeight,
                lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
            )
            val measurer = rememberTextMeasurer()
            val text = shown(field.text, AMOUNT_SIZES[0]).text.text
            val room = constraints.maxWidth * 0.94f
            val size = remember(text, room, style, measurer) {
                AMOUNT_SIZES.firstOrNull {
                    (!small || it <= 40f) && measurer.measure(shown(field.text, it).text, style.copy(fontSize = it.sp), softWrap = false, maxLines = 1).size.width <= room
                } ?: AMOUNT_SIZES.last()
            }
            val fontSize by animateFloatAsState(size)
            var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
            BasicTextField(
                value = field,
                onValueChange = { v ->
                    val pasted = v.text.length - (field.text.length - field.selection.length) > 1
                    val typed = Num.typed(if (pasted) Num.ungrouped(v.text, decimals) else v.text, decimals)
                    val changed = typed != field.text
                    field = when {
                        typed == v.text -> v
                        pasted -> atEnd(typed)
                        // What was dropped must not leave the cursor further on than it was typed.
                        else -> TextFieldValue(typed, TextRange(Num.typed(v.text.take(v.selection.end), decimals).length.coerceAtMost(typed.length)))
                    }
                    if (changed) {
                        current = if (inFiat) Num.parseDecimal(typed)?.let { Fiat.toSats(it) } else typed.toLongOrNull()
                        reportFiat()
                        onChange(current)
                    }
                },
                singleLine = true,
                textStyle = style.copy(fontSize = fontSize.sp),
                cursorBrush = caret(layout, fontSize),
                onTextLayout = { layout = it },
                visualTransformation = { shown(it.text, fontSize) },
                keyboardOptions = KeyboardOptions(keyboardType = if (decimals > 0) KeyboardType.Decimal else KeyboardType.Number, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = {
                    defaultKeyboardAction(ImeAction.Done)
                    if ((current ?: 0) > 0) onDone?.invoke()
                }),
                // The same height at every size of the digits, with and without a smaller unit.
                modifier = Modifier.fillMaxWidth().height(if (any) 44.dp else with(LocalDensity.current) { lineHeight.toDp() }).focusRequester(focus).onFocusChanged { focused = it.isFocused }
                    .semantics { contentDescription = if (field.text.isEmpty()) "Amount" else "Amount, $text" },
                decorationBox = { digits ->
                    Box(contentAlignment = Alignment.Center) {
                        Box(Modifier.alpha(if (any) 0f else 1f), propagateMinConstraints = true) { digits() }
                        if (any) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text("Any amount", style = heroSecondStyle(), color = MaterialTheme.colorScheme.onSurface)
                                Spacer(Modifier.width(8.dp))
                                Icon(Icons.Outlined.Edit, null, Modifier.size(18.dp), tint = Teal)
                            }
                        }
                    }
                },
            )
            // After the field, which must be there to take the focus.
            LaunchedEffect(optional) {
                if (optional || field.text.isNotEmpty()) return@LaunchedEffect
                // Android opens the keyboard only for a focused window (a sheet may still be closing).
                snapshotFlow { window.isWindowFocused }.first { it }
                focus.requestFocus()
            }
        }
        if (fiatOk && !any) {
            val turn by animateFloatAsState(if (inFiat) 180f else 0f)
            Row(
                Modifier.clip(CircleShape).clickable(onClickLabel = "Switch unit") {
                    inFiat = !inFiat
                    field = atEnd(written(current))
                    reportFiat()
                }.heightIn(min = if (small) 32.dp else 40.dp).padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (inFiat) formatSats(current ?: 0) else "≈ " + Fiat.formatSats(current ?: 0).orEmpty(),
                    style = heroSecondStyle(),
                    color = muted,
                    maxLines = 1,
                )
                Spacer(Modifier.width(8.dp))
                Icon(AppIcons.Swap, null, Modifier.size(20.dp).rotate(turn), tint = Teal)
            }
        }
        if (supporting != null) Text(supporting, style = MaterialTheme.typography.bodyMedium, color = muted)
    }
}

/** Digit sizes in sp: the biggest that fits is used. */
private val AMOUNT_SIZES = listOf(64f, 56f, 48f, 40f, 36f, 30f, 24f, 18f)

/** The height of Manrope's digits, as a part of the font size. */
private const val DIGIT_HEIGHT = 0.72f

/**
 * The cursor as tall as the digits, with a little to spare. The field draws it over the whole
 * line, which is higher, and where the digits sit in a line differs between text engines: so its
 * ends are made clear from where this layout really put them.
 */
@Composable
private fun caret(layout: TextLayoutResult?, fontSize: Float): Brush {
    val (top, bottom) = brandColors()
    val line = layout?.size?.height?.toFloat()?.takeIf { it > 0 } ?: return SolidColor(Color.Transparent)
    val size = with(LocalDensity.current) { fontSize.sp.toPx() }
    val spare = size * 0.07f
    val from = ((layout.firstBaseline - size * DIGIT_HEIGHT - spare) / line).coerceIn(0f, 1f)
    val to = ((layout.firstBaseline + spare) / line).coerceIn(from, 1f)
    return Brush.verticalGradient(from to Color.Transparent, from to top, to to bottom, to to Color.Transparent, startY = 0f, endY = line)
}

/**
 * A typed amount as shown: grouped, with the unit before or after it (letters smaller than the
 * digits, which are `size` sp). Nothing typed yet shows a muted 0. The cursor stays among the digits.
 */
internal fun amountText(typed: String, before: String, after: String, muted: Color, size: Float): TransformedText {
    val digits = if (typed.isEmpty()) "0" else Num.grouped(typed)
    fun unit(s: String) = SpanStyle(color = muted, fontSize = (if (s.any(Char::isLetter)) size * 0.36f else size).sp)
    // A symbol right before the digits ("€") gets a little room; a code ("PLN ") has its space.
    val gap = if (before.isEmpty() || before.last().isWhitespace() || before.last() == '\u00A0') "" else "\u00A0"
    val start = before.length + gap.length
    val text = buildAnnotatedString {
        withStyle(unit(before)) { append(before) }
        withStyle(SpanStyle(fontSize = (size * 0.6f).sp)) { append(gap) }
        if (typed.isEmpty()) withStyle(SpanStyle(color = muted.copy(alpha = 0.5f))) { append(digits) } else append(digits)
        withStyle(unit(after)) { append(after) }
    }
    // Where the cursor is shown after each typed character; grouping marks are only shown.
    val at = IntArray(typed.length + 1)
    at[0] = start
    var n = 0
    digits.forEachIndexed { i, c ->
        if (n < typed.length && (c.isDigit() || c == typed[n])) at[++n] = start + i + 1
    }
    return TransformedText(text, OffsetMap(at))
}

/** `at`: the shown offset of each typed one. */
private class OffsetMap(private val at: IntArray) : OffsetMapping {
    override fun originalToTransformed(offset: Int) = at[offset.coerceIn(at.indices)]
    override fun transformedToOriginal(offset: Int) = at.indexOfLast { it <= offset }.coerceAtLeast(0)
}
