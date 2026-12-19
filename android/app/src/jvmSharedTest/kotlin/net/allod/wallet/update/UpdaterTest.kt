package net.allod.wallet.update

import java.util.concurrent.Callable
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdaterTest {
    private val update = Pick.Update(
        Release("r", "0.7.0", "main", "notes", 1, listOf("a")),
        ReleaseAsset("a", "b".repeat(64), Nip82.APK_MIME, 7, "0.7.0", emptyList(), 1000, emptyList(), null, emptySet(), null, null),
        required = false,
    )

    @After fun reset() {
        Updater.state.value = Updater.State.Idle
    }

    @Test fun aTapShowsTheDownloadAtOnceAndASecondOneDoesNothing() {
        Updater.state.value = Updater.State.Available(update)
        assertTrue(Updater.begin(update, allowed = true))
        assertEquals(Updater.State.Downloading(update, 0, 1000), Updater.state.value)
        assertFalse(Updater.begin(update, allowed = true))
        Updater.state.value = Updater.State.Installing(update)
        assertFalse(Updater.begin(update, allowed = true))
        assertEquals(Updater.State.Installing(update), Updater.state.value)
        // After a failure the button works again.
        Updater.state.value = Updater.State.Failed("no network", update)
        assertTrue(Updater.begin(update, allowed = true))
    }

    @Test fun tapsAtTheSameTimeStartOneDownload() {
        val pool = Executors.newFixedThreadPool(8)
        try {
            repeat(200) {
                Updater.state.value = Updater.State.Available(update)
                val go = CountDownLatch(1)
                val taps = List(8) { pool.submit(Callable { go.await(); Updater.begin(update, allowed = true) }) }
                go.countDown()
                assertEquals(1, taps.count { it.get() })
            }
        } finally {
            pool.shutdownNow()
        }
    }

    @Test fun asksForPermissionFirst() {
        Updater.state.value = Updater.State.Available(update)
        assertFalse(Updater.begin(update, allowed = false))
        assertEquals(Updater.State.NeedsPermission(update), Updater.state.value)
        assertTrue(Updater.begin(update, allowed = true))
    }
}
