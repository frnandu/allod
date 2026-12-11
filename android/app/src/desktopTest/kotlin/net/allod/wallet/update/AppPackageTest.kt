package net.allod.wallet.update

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AppPackageTest {
    @Test fun detectsHowItWasInstalled() {
        val dir = Files.createTempDirectory("allod-pkg").toFile()
        val image = File(dir, "Allod-x86_64.AppImage").apply { writeText("x") }
        val list = File(dir, "allod.list").apply { writeText("/.\n/opt/allod\n/opt/allod/bin/Allod\n") }
        assertEquals(AppPackage.Kind.AppImage(image), AppPackage.detect(image.path, "/tmp/.mount_x/bin/Allod", list))
        assertEquals(AppPackage.Kind.Deb(File("/opt/allod/bin/Allod")), AppPackage.detect(null, "/opt/allod/bin/Allod", list))
        assertEquals(AppPackage.Kind.Deb(File("/opt/allod/bin/Allod")), AppPackage.detect("", "/opt/allod/bin/Allod", list))
        // Run from Gradle, or from a folder dpkg does not know.
        assertEquals(AppPackage.Kind.Other, AppPackage.detect(null, null, list))
        assertEquals(AppPackage.Kind.Other, AppPackage.detect(null, "/home/u/Allod/bin/Allod", list))
        assertEquals(AppPackage.Kind.Other, AppPackage.detect(null, "/opt/allod/bin/Allod", File(dir, "missing.list")))
        dir.deleteRecursively()
    }

    @Test fun platforms() {
        assertEquals("linux-x86_64", AppPackage.platform("Linux", "amd64"))
        assertEquals("linux-aarch64", AppPackage.platform("Linux", "aarch64"))
        assertNull(AppPackage.platform("Mac OS X", "aarch64"))
        assertNull(AppPackage.platform("Linux", "riscv64"))
    }

    @Test fun appImageMagic() {
        val head = byteArrayOf(0x7f, 'E'.code.toByte(), 'L'.code.toByte(), 'F'.code.toByte(), 2, 1, 1, 0, 'A'.code.toByte(), 'I'.code.toByte(), 2)
        assertTrue(AppPackage.isAppImage(head))
        assertFalse(AppPackage.isAppImage(head.copyOf().also { it[10] = 1 }))
        assertFalse(AppPackage.isAppImage("!<arch>\ndebian".toByteArray()))
    }

    @Test fun debianVersions() {
        assertEquals("0.5.0~rc1", AppPackage.debVersion("0.5.0-rc1"))
        assertEquals("0.5.0", AppPackage.debVersion("0.5.0"))
        assertEquals("0.5.0~rc1", AppPackage.debUpstream("0.5.0~rc1-1"))
        assertEquals("0.4.7", AppPackage.debUpstream("0.4.7-1"))
        assertEquals("0.4.7", AppPackage.debUpstream("0.4.7"))
        assertEquals(mapOf("Package" to "allod", "Version" to "0.4.7-1"), AppPackage.debFields("Package: allod\nVersion: 0.4.7-1\n"))
    }
}
