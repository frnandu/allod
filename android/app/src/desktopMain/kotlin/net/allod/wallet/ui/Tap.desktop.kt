package net.allod.wallet.ui

import androidx.compose.runtime.Composable
import net.allod.wallet.Context

/** No NFC on the desktop. */
@Composable
actual fun rememberTapToReceive(link: String?, onRead: () -> Unit): Nfc = Nfc.NONE

@Composable
actual fun rememberTapToPay(active: Boolean, onError: (String) -> Unit, onResult: (String) -> Unit): Nfc = Nfc.NONE

actual fun openNfcSettings(ctx: Context) = Unit
