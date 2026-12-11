package net.allod.wallet.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Slider
import androidx.compose.ui.Alignment
import androidx.compose.ui.text.font.FontWeight
import kotlin.math.roundToInt
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import net.allod.wallet.LocalContext
import net.allod.wallet.Context
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import net.allod.wallet.AppLock
import net.allod.wallet.PlatformKind
import net.allod.wallet.platformKind
import net.allod.wallet.SecureStore
import net.allod.wallet.Units
import net.allod.wallet.formatSats

/** Slider positions: roughly ×2–×2.5 apart, from 1,000 to 1,000,000. */
private val STEPS = listOf(1_000L, 2_000L, 5_000L, 10_000L, 20_000L, 50_000L, 100_000L, 200_000L, 500_000L, 1_000_000L)

/** The slider position closest to `sats` (on a log scale), for amounts typed in by hand. */
private fun stepIndex(sats: Long): Int =
    STEPS.indices.minBy { kotlin.math.abs(kotlin.math.ln(STEPS[it].toDouble()) - kotlin.math.ln(sats.coerceAtLeast(1).toDouble())) }

/**
 * Settings → Security: fingerprint or screen lock for opening the app and/or paying, an
 * optional amount below which payments go through without asking, and where the wallet keys
 * are kept. Every change here needs an unlock first.
 */
@Composable
fun SecurityScreen(nav: Nav) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val on by AppLock.enabled.collectAsState()
    val lockScope by AppLock.scope.collectAsState()
    val thresholdOn by AppLock.thresholdOn.collectAsState()
    val threshold by AppLock.thresholdSats.collectAsState()
    val bip177 by Units.bip177.collectAsState()
    val available = remember { AppLock.available(ctx) }
    val level = remember { SecureStore.levelLabel() }
    var amountDialog by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    /** The amount while the slider is dragged; null shows the saved one. */
    var draft by remember { mutableStateOf<Long?>(null) }

    /** Asks for the unlock, then saves; nothing changes when the user cancels. */
    fun change(
        newOn: Boolean = on,
        newScope: AppLock.Scope = lockScope,
        newThresholdOn: Boolean = thresholdOn,
        newThreshold: Long = threshold,
    ) {
        error = null
        scope.launch {
            if (!AppLock.authenticate(ctx, "Change security settings")) {
                error = "Not changed: the unlock was cancelled"
                draft = null
                return@launch
            }
            AppLock.save(ctx, newOn, newScope, newThresholdOn, newThreshold)
            draft = null
        }
    }

    AppScreen("Security", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section("Unlock") {
                SettingRow(
                    "Fingerprint or screen lock",
                    when {
                        !available && platformKind == PlatformKind.DESKTOP -> "Not available on this computer"
                        !available -> "Set a screen lock in Android's settings first"
                        on -> "Asked before ${if (lockScope == AppLock.Scope.PAYMENTS) "payments" else "opening the app and before payments"}"
                        else -> "Off"
                    },
                    trailing = { Switch(checked = on, enabled = available, onCheckedChange = { change(newOn = it) }) },
                ) { if (available) change(newOn = !on) }
            }
            if (on) {
                Section("Ask when") {
                    SettingRow(
                        "Opening the app and paying",
                        "Again after 30 seconds in the background",
                        trailing = { RadioButton(lockScope == AppLock.Scope.APP_AND_PAYMENTS, onClick = { change(newScope = AppLock.Scope.APP_AND_PAYMENTS) }) },
                    ) { if (lockScope != AppLock.Scope.APP_AND_PAYMENTS) change(newScope = AppLock.Scope.APP_AND_PAYMENTS) }
                    SettingRow(
                        "Only paying",
                        "The balance and history stay open",
                        divider = true,
                        trailing = { RadioButton(lockScope == AppLock.Scope.PAYMENTS, onClick = { change(newScope = AppLock.Scope.PAYMENTS) }) },
                    ) { if (lockScope != AppLock.Scope.PAYMENTS) change(newScope = AppLock.Scope.PAYMENTS) }
                }
                Section("Payments") {
                    SettingRow(
                        "Only above an amount",
                        if (thresholdOn) "Payments up to ${formatSats(threshold, bip177 = bip177)} go through without asking" else "Every payment asks",
                        trailing = { Switch(checked = thresholdOn, onCheckedChange = { change(newThresholdOn = it) }) },
                    ) { change(newThresholdOn = !thresholdOn) }
                    if (thresholdOn) {
                        val shown = draft ?: threshold
                        HorizontalDivider(Modifier.padding(start = 16.dp), color = MaterialTheme.colorScheme.outlineVariant)
                        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text("Ask above", style = MaterialTheme.typography.bodyLarge)
                                    Text(
                                        formatSats(shown, bip177 = bip177),
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                }
                                TextButton(onClick = { amountDialog = true }) { Text("Custom") }
                            }
                            Slider(
                                value = stepIndex(shown).toFloat(),
                                onValueChange = { draft = STEPS[it.roundToInt().coerceIn(STEPS.indices)] },
                                onValueChangeFinished = {
                                    val v = draft
                                    if (v != null && v != threshold) change(newThreshold = v) else draft = null
                                },
                                valueRange = 0f..STEPS.lastIndex.toFloat(),
                                steps = STEPS.size - 2,
                            )
                            Row {
                                Text(formatSats(STEPS.first(), bip177 = bip177), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                Spacer(Modifier.weight(1f))
                                Text(formatSats(STEPS.last(), bip177 = bip177), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
                Text(
                    "A payment whose amount is not known in advance (an offer priced in a fiat currency without a rate) always asks.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp),
                )
            }
            error?.let { ErrorText(it) }
            Section("Stored connections") {
                SettingRow(
                    "Encrypted",
                    "Connection secrets are encrypted with a key kept in $level",
                )
            }
        }
    }

    if (amountDialog) {
        var text by remember { mutableStateOf(threshold.toString()) }
        val value = text.filter(Char::isDigit).toLongOrNull()
        AlertDialog(
            onDismissRequest = { amountDialog = false },
            title = { Text("Ask above") },
            // Any amount, also between or beyond the slider's steps.
            text = {
                OutlinedTextField(
                    text,
                    { text = it.filter(Char::isDigit).take(12) },
                    suffix = { Text(Units.name(bip177)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(enabled = value != null && value > 0, onClick = {
                    amountDialog = false
                    change(newThreshold = value!!)
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { amountDialog = false }) { Text("Cancel") } },
        )
    }
}
