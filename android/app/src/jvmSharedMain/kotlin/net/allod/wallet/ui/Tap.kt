package net.allod.wallet.ui

import androidx.compose.runtime.Composable
import net.allod.wallet.Context

/*
 * NFC: being paid by holding the payer's phone against this one, and paying by holding this one
 * against another phone or a tag. What is exchanged is in pay/Tap.kt.
 */

/** Whether this device can do something over NFC: not at all, once NFC is turned on, or now. */
enum class Nfc { NONE, OFF, ON }

/**
 * While `link` is set and the app is in front, a phone held against this one reads it as from a
 * tag; `onRead` is called each time one did. Returns whether that works here.
 */
@Composable
expect fun rememberTapToReceive(link: String?, onRead: () -> Unit): Nfc

/**
 * While `active` and the app is in front, tags and phones held against this one are read here
 * instead of opening an app. The last one shown gets what was read. Returns whether that works.
 */
@Composable
expect fun rememberTapToPay(active: Boolean, onError: (String) -> Unit, onResult: (String) -> Unit): Nfc

/** Opens the system's NFC switch. */
expect fun openNfcSettings(ctx: Context)
