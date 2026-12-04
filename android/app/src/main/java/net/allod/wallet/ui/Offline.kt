package net.allod.wallet.ui

import android.net.ConnectivityManager
import android.net.Network
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import net.allod.wallet.Wallets

/** Whether the phone has a network, as Android reports it. */
@Composable
fun rememberOnline(): Boolean {
    val ctx = LocalContext.current
    val manager = remember { ctx.getSystemService(ConnectivityManager::class.java) }
    var online by remember { mutableStateOf(manager.activeNetwork != null) }
    DisposableEffect(manager) {
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                online = true
            }

            override fun onLost(network: Network) {
                online = false
            }
        }
        manager.registerDefaultNetworkCallback(callback)
        online = manager.activeNetwork != null
        onDispose { manager.unregisterNetworkCallback(callback) }
    }
    return online
}

/**
 * A small top bar warning while the phone is offline or the wallet did not answer: what is on
 * screen may be old. Tapping it says why.
 */
@Composable
fun OfflineIndicator(walletId: String) {
    val online = rememberOnline()
    val failures by Wallets.unreachable.collectAsState()
    val failure = failures[walletId]
    var details by remember { mutableStateOf(false) }
    if (online && failure == null) return
    val title = if (online) "Wallet not answering" else "Offline"
    IconButton(onClick = { details = true }) {
        Icon(AppIcons.CloudOff, title, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if (details) {
        AlertDialog(
            onDismissRequest = { details = false },
            confirmButton = { TextButton(onClick = { details = false }) { Text("OK") } },
            title = { Text(title) },
            text = {
                val why = if (online) failure else "The phone has no network connection."
                Text("$why\n\nWhat you see may be out of date. Pull down to try again.")
            },
        )
    }
}
