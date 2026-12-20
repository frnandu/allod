package net.allod.wallet.ui

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.unit.Density
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import net.allod.wallet.AppLock

/** A sheet or dialog is a window above the lock screen: while locked, it is not there at all. */
class LockedSurfacesTest {
    @AfterTest
    fun unlock() {
        AppLock.locked.value = false
    }

    /** Whether the content of `surface` was composed, with the app locked or not. */
    private fun composed(locked: Boolean, surface: @Composable (@Composable () -> Unit) -> Unit): Boolean {
        AppLock.locked.value = locked
        var shown = false
        val scene = ImageComposeScene(720, 600, Density(2f)) {
            AllodTheme { surface { SideEffect { shown = true }; Text("balance") } }
        }
        repeat(3) { scene.render(it * 16_000_000L) }
        scene.close()
        return shown
    }

    @Test
    fun aSheetIsNotShownWhileLocked() {
        val sheet: @Composable (@Composable () -> Unit) -> Unit = { content -> AppBottomSheet({}) { content() } }
        assertEquals(false, composed(locked = true, sheet))
        assertEquals(true, composed(locked = false, sheet))
    }

    @Test
    fun aDialogIsNotShownWhileLocked() {
        val dialog: @Composable (@Composable () -> Unit) -> Unit = { content -> AppAlertDialog({}, confirmButton = {}, text = content) }
        assertEquals(false, composed(locked = true, dialog))
        assertEquals(true, composed(locked = false, dialog))
    }
}
