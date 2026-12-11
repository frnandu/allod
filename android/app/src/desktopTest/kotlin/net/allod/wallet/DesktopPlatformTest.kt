package net.allod.wallet

import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermission
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopPlatformTest {
    companion object {
        private val dir: File = Files.createTempDirectory("allod-desktop-test").toFile().also {
            System.setProperty("allod.desktop.dir", it.path)
        }
    }

    @Test
    fun prefsAreSavedAndReadBack() {
        assertEquals(dir, DesktopContext.dir)
        val p = DesktopContext.prefs("test")
        p.edit().putString("s", "x").putBoolean("b", true).putLong("l", 1L shl 40).putInt("i", 7)
            .putStringSet("set", setOf("a", "b")).commit()
        assertEquals("x", p.getString("s", null))
        assertTrue(p.getBoolean("b", false))
        assertEquals(1L shl 40, p.getLong("l", 0))
        assertEquals(7, p.getInt("i", 0))
        assertEquals(setOf("a", "b"), p.getStringSet("set", null))
        p.edit().remove("s").putString("i2", null).apply()
        assertNull(p.getString("s", null))
        assertFalse(p.contains("i2"))

        val file = File(dir, "prefs/test.json")
        assertTrue(file.readText().contains("\"l\""))
        assertEquals(setOf(PosixFilePermission.OWNER_READ, PosixFilePermission.OWNER_WRITE), Files.getPosixFilePermissions(file.toPath()))
    }

    @Test
    fun secureStoreRoundTrips() {
        val a = SecureStore.encrypt("nostr+walletconnect://secret")
        val b = SecureStore.encrypt("nostr+walletconnect://secret")
        assertTrue(a.startsWith("d1:"))
        assertNotEquals("a fresh IV each time", a, b)
        assertFalse(a.contains("secret"))
        assertEquals("nostr+walletconnect://secret", SecureStore.decrypt(a))
        assertFalse(SecureStore.isOld(a))
        val key = File(dir, "secret.key")
        assertEquals(setOf(PosixFilePermission.OWNER_READ, PosixFilePermission.OWNER_WRITE), Files.getPosixFilePermissions(key.toPath()))
    }
}
