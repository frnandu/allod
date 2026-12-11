package net.allod.wallet.ui

import androidx.compose.runtime.Composable
import net.allod.wallet.Context

/*
 * What the UI asks of the platform: clipboard, sharing, links, the system back action,
 * the network state, permissions and the QR camera.
 */

fun copyText(ctx: Context, label: String, text: String) = copyToClipboard(ctx, label, text, sensitive = false)

/** Copies text; `sensitive` keeps it out of clipboard previews and history where the system allows. */
expect fun copyToClipboard(ctx: Context, label: String, text: String, sensitive: Boolean)

/** Empties the clipboard. */
expect fun clearClipboard(ctx: Context)

/** The clipboard's text ("" when empty or not readable now). */
expect fun clipboardText(ctx: Context): String

/** The system's share sheet (Android); the desktop copies the text instead. */
expect fun shareText(ctx: Context, text: String)

/** Opens a link in the browser or the app that handles it; false when nothing could. */
expect fun openUrl(ctx: Context, url: String): Boolean

/** Opens an app's page in the installed store (Play, F-Droid, ...), else in the browser. */
expect fun openStore(ctx: Context, pkg: String)

/** False when the system's animations are turned off. */
expect fun animationsEnabled(ctx: Context): Boolean

/** The system back action (Android's back gesture; Escape on the desktop). */
@Composable
expect fun BackHandler(enabled: Boolean = true, onBack: () -> Unit)

/** Whether the device has a network; updates while shown. */
@Composable
expect fun rememberOnline(): Boolean

/** Asks for the notification permission where the platform needs one (Android 13+). */
@Composable
expect fun rememberNotificationPermission(): () -> Unit

/** Whether this platform scans QR codes with a camera. */
expect val hasCamera: Boolean
