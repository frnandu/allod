package net.allod.wallet.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import net.allod.wallet.LocalContext
import net.allod.wallet.Context
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.launch
import net.allod.wallet.Wallets
import net.allod.wallet.update.Pick
import net.allod.wallet.update.Updater
import net.allod.wallet.update.Updater.State

/** Release notes as plain text: no bidi controls, bounded length. */
private fun notesText(s: String): String =
    s.replace(Regex("[\\u061C\\u200E\\u200F\\u202A-\\u202E\\u2066-\\u2069]"), "").trim().let { if (it.length > 4000) it.take(4000) + "…" else it }

private fun mb(bytes: Long) = String.format(net.allod.wallet.Num.locale(), "%.1f MB", bytes / 1_048_576.0)

/** One line for Settings → About. */
fun updateSummary(s: State): String = when (s) {
    State.Idle -> "Not checked yet"
    State.Checking -> "Checking…"
    is State.UpToDate -> "Up to date"
    is State.Available -> "Version ${s.update.release.version} available" + if (s.update.required) " (required)" else ""
    is State.Unusable -> "Version ${s.version} can't be installed here"
    is State.Downloading -> "Downloading ${s.update.release.version}…"
    is State.Installing -> "Installing ${s.update.release.version}…"
    is State.NeedsPermission -> "Version ${s.update.release.version}: allow installing first"
    is State.Failed -> "Check failed"
}

/** Home: a band when an update is waiting. */
@Composable
fun UpdateBanner(nav: Nav) {
    val s by Updater.state.collectAsState()
    val u = when (s) {
        is State.Available -> (s as State.Available).update
        is State.NeedsPermission -> (s as State.NeedsPermission).update
        is State.Downloading -> (s as State.Downloading).update
        else -> return
    }
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = if (u.required) Tint.dangerBg else Tint.accentBg,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp).clickable { nav.go(Route.Update) },
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    if (u.required) "Required update: ${u.release.version}" else "Update available: ${u.release.version}",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    if (u.required) "This version is no longer supported" else "Tap to see what's new and install",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
fun UpdateScreen(nav: Nav) {
    val ctx = LocalContext.current
    val s by Updater.state.collectAsState()
    val auto by Updater.autoCheck.collectAsState()
    LaunchedEffect(Unit) { if (s is State.Idle || s is State.Failed && (s as State.Failed).update == null) Updater.check(ctx) }
    // Back from Android's "install unknown apps" switch: carry on when it is now allowed.
    LifecycleResumeEffect(s) {
        val st = s
        if (st is State.NeedsPermission && Updater.canInstall(ctx)) Wallets.scope.launch { Updater.downloadAndInstall(ctx, st.update) }
        onPauseOrDispose {}
    }

    AppScreen("App updates", onBack = nav::back) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section {
                SettingRow("Installed", "${net.allod.wallet.update.AppPackage.versionName} (${net.allod.wallet.update.AppPackage.versionCode})")
                SettingRow("Status", updateSummary(s), divider = true)
            }
            val update: Pick.Update? = when (val st = s) {
                is State.Available -> st.update
                is State.Downloading -> st.update
                is State.Installing -> st.update
                is State.NeedsPermission -> st.update
                is State.Failed -> st.update
                else -> null
            }
            if (update != null) {
                Section("Version ${update.release.version}") {
                    val a = update.asset
                    SettingRow(
                        "Released " + java.text.DateFormat.getDateInstance(java.text.DateFormat.MEDIUM).format(java.util.Date(update.release.releasedAt * 1000)),
                        listOfNotNull("version code ${a.versionCode}", a.size?.let(::mb), a.variant).joinToString(" · "),
                    )
                    val notes = notesText(update.release.notes)
                    if (notes.isNotEmpty()) {
                        Text(notes, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(16.dp))
                    }
                }
                when (val st = s) {
                    is State.Downloading -> {
                        val total = st.total
                        if (total != null && total > 0) {
                            LinearProgressIndicator(progress = { (st.done.toFloat() / total).coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
                        } else {
                            LinearProgressIndicator(Modifier.fillMaxWidth())
                        }
                        Text(
                            "Downloading ${mb(st.done)}" + (total?.let { " of ${mb(it)}" } ?: ""),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    is State.Installing -> Text("Android is installing the update; the app restarts when it is done.", style = MaterialTheme.typography.bodyMedium)
                    is State.NeedsPermission -> {
                        Text(
                            "Android needs your permission for Allod to install updates. Turn on \"Allow from this source\", then come back.",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                        GradientButton(onClick = { net.allod.wallet.update.AppPackage.openInstallPermission(ctx) }, modifier = Modifier.fillMaxWidth()) { Text("Open Android settings") }
                    }
                    else -> {
                        if (st is State.Failed) ErrorText(st.message)
                        GradientButton(
                            onClick = { Wallets.scope.launch { Updater.downloadAndInstall(ctx, update) } },
                            modifier = Modifier.fillMaxWidth(),
                        ) { Text("Download and install") }
                    }
                }
            } else {
                when (val st = s) {
                    is State.Unusable -> ErrorText("Version ${st.version} is out, but ${st.reason}.")
                    is State.Failed -> ErrorText(st.message)
                    else -> {}
                }
            }
            GradientOutlinedButton(
                enabled = s !is State.Checking && s !is State.Downloading && s !is State.Installing,
                onClick = { Wallets.scope.launch { Updater.check(ctx) } },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(if (s is State.Checking) "Checking…" else "Check again") }
            Section {
                SettingRow(
                    "Check automatically",
                    "Every 12 hours when the app opens",
                    trailing = { Switch(checked = auto, onCheckedChange = { Updater.setAutoCheck(ctx, it) }) },
                ) { Updater.setAutoCheck(ctx, !auto) }
            }
            Text(
                "Releases are Nostr events (NIP-82, as used by Zapstore) signed by the Allod release key. " +
                    "The download must match the signed hash and be signed with the same key as this app; Android checks it again before installing.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
            Spacer(Modifier.width(1.dp))
        }
    }
}

/**
 * Slides up once after an update: what is new in this version, and a suggested zap to the
 * app with what has been zapped so far (as Zapstore counts it).
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun WhatsNewSheet(nav: Nav, info: Updater.WhatsNew, onClose: () -> Unit) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var notes by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(info.notes) }
    var loadingNotes by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(info.notes == null) }
    var total by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<net.allod.wallet.update.ZapTotal?>(null) }
    var busy by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<Long?>(null) }
    var error by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<String?>(null) }
    val hasWallet = Wallets.list.collectAsState().value.isNotEmpty()
    LaunchedEffect(Unit) {
        if (notes == null) notes = Updater.notesFor(info.version)
        loadingNotes = false
    }
    LaunchedEffect(Unit) { total = net.allod.wallet.update.AppZaps.total() }

    androidx.compose.material3.ModalBottomSheet(onDismissRequest = onClose) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = 24.dp).padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("What's new in ${info.version}", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
            val text = notes?.let(::notesText)?.takeIf { it.isNotEmpty() }
            Column(Modifier.fillMaxWidth().heightIn(max = 280.dp).verticalScroll(rememberScrollState())) {
                Text(
                    text ?: if (loadingNotes) "Loading the release notes…" else "Allod was updated to ${info.version}.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (text == null) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                )
            }
            androidx.compose.material3.HorizontalDivider()
            Text("Enjoying the update? Zap the developers ⚡", style = MaterialTheme.typography.titleSmall)
            total?.let { t ->
                Text(
                    if (t.count == 0) "Be the first to zap Allod." else "${net.allod.wallet.formatSats(t.sats)} zapped to Allod so far in ${t.count} ${if (t.count == 1) "zap" else "zaps"}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                for ((emoji, sats) in listOf("☕" to 1_000L, "🍕" to 5_000L, "🚀" to 10_000L)) {
                    val suggested = sats == 5_000L
                    val content: @Composable () -> Unit = {
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(if (busy == sats) "…" else emoji, style = MaterialTheme.typography.headlineSmall)
                            Text("${sats / 1000}k", style = MaterialTheme.typography.titleSmall)
                        }
                    }
                    val onClick = {
                        busy = sats
                        error = null
                        scope.launch {
                            try {
                                val target = net.allod.wallet.update.AppZaps.invoice(sats)
                                onClose()
                                nav.go(Route.Confirm(target))
                            } catch (e: Exception) {
                                error = e.message ?: "Could not create the zap"
                            }
                            busy = null
                        }
                        Unit
                    }
                    val pad = androidx.compose.foundation.layout.PaddingValues(vertical = 10.dp)
                    if (suggested) {
                        GradientButton(onClick = onClick, enabled = hasWallet && busy == null, modifier = Modifier.weight(1f), contentPadding = pad) { content() }
                    } else {
                        GradientOutlinedButton(onClick = onClick, enabled = hasWallet && busy == null, modifier = Modifier.weight(1f), contentPadding = pad) { content() }
                    }
                }
            }
            if (!hasWallet) Text("Connect a wallet to zap.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            error?.let { ErrorText(it) }
            androidx.compose.material3.TextButton(onClick = onClose, modifier = Modifier.align(Alignment.End)) { Text("Not now") }
        }
    }
}
