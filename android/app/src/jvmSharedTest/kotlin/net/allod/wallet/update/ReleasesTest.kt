package net.allod.wallet.update

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReleasesTest {
    private val app = "me.allod"
    private val cert = "a".repeat(64)
    private fun hex(c: Char) = c.toString().repeat(64)

    private fun event(kind: Int, id: String, created: Long, vararg tags: List<String>) = JSONObject()
        .put("kind", kind).put("id", id).put("created_at", created).put("content", "notes")
        .put("tags", JSONArray(tags.map { JSONArray(it) }))

    private fun release(version: String, assetId: String, channel: String = "main", created: Long = 1) = event(
        30063, hex('r'), created,
        listOf("i", app), listOf("version", version), listOf("d", "$app@$version"), listOf("c", channel),
        listOf("f", "android-arm64-v8a"), listOf("e", assetId),
    )

    private fun asset(id: String, code: Long, abi: String = "android-arm64-v8a", minSdk: Int = 26, certHash: String = cert, minAllowed: Long? = null) =
        event(
            3063, id, 1,
            listOf("i", app), listOf("x", hex('b')), listOf("version", "x"), listOf("m", Nip82.APK_MIME), listOf("f", abi),
            listOf("url", "https://cdn.example/${hex('b')}"), listOf("url", "http://insecure.example/a.apk"),
            listOf("version_code", code.toString()), listOf("min_platform_version", minSdk.toString()), listOf("apk_certificate_hash", certHash),
            *listOfNotNull(minAllowed?.let { listOf("min_allowed_version_code", it.toString()) }).toTypedArray(),
        )

    @Test fun versions() {
        assertTrue(Versions.compare("0.3.0", "0.2.10") > 0)
        assertTrue(Versions.compare("1.0.0-rc1", "1.0.0") < 0)
        assertTrue(Versions.compare("1.0.0-alpha", "1.0.0-beta") < 0)
        assertTrue(Versions.compare("1.0.0-dev", "1.0.0-alpha") < 0)
        assertTrue(Versions.compare("1.0", "1.0.0") < 0)
        assertTrue(Versions.compare("v0.2.0", "0.2.0-poc") > 0)
        assertEquals(0, Versions.compare("1.2.3", "v1.2.3"))
    }

    @Test fun releaseParsing() {
        val ok = Release.parse(release("0.3.0", hex('1')), app, "main")!!
        assertEquals("0.3.0", ok.version)
        assertNull(Release.parse(release("0.3.0", hex('1'), channel = "nightly"), app, "main"))
        assertNull(Release.parse(release("0.3.0", hex('1')), "other.app", "main"))
        val newest = Release.newest(listOf(release("0.2.10", hex('1')), release("0.3.0", hex('2')), release("0.3.0-rc1", hex('3'))).map { Release.parse(it, app, "main")!! })
        assertEquals("0.3.0", newest!!.version)
    }

    @Test fun assetParsingKeepsHttpsOnly() {
        val a = ReleaseAsset.parse(asset(hex('1'), 3), app)!!
        assertEquals(listOf("https://cdn.example/${hex('b')}"), a.urls)
        assertNull(ReleaseAsset.parse(asset(hex('1'), 3, certHash = "nothex"), app))
    }

    private fun linux(id: String, mime: String, platform: String = "linux-x86_64") = event(
        3063, id, 1,
        listOf("i", app), listOf("x", hex('c')), listOf("version", "0.3.0"), listOf("m", mime), listOf("f", platform),
        listOf("url", "https://cdn.example/${hex('c')}"),
    )

    @Test fun desktopAssetsNeedNoVersionCode() {
        val deb = ReleaseAsset.parse(linux(hex('1'), Nip82.DEB_MIME), app)!!
        assertNull(deb.versionCode)
        assertEquals("deb", deb.extension)
        assertEquals("AppImage", ReleaseAsset.parse(linux(hex('1'), Nip82.APPIMAGE_MIME), app)!!.extension)
        assertNull(ReleaseAsset.parse(linux(hex('1'), "application/octet-stream"), app))
        // An APK still needs its version code and certificate.
        assertNull(ReleaseAsset.parse(linux(hex('1'), Nip82.APK_MIME), app))
    }

    @Test fun desktopPicking() {
        val assets = listOf(linux(hex('1'), Nip82.DEB_MIME), linux(hex('2'), Nip82.APPIMAGE_MIME), asset(hex('3'), 3))
        val r = Release.parse(
            event(
                30063, hex('r'), 1, listOf("i", app), listOf("version", "0.3.0"), listOf("d", "$app@0.3.0"), listOf("c", "main"),
                listOf("e", hex('1')), listOf("e", hex('2')), listOf("e", hex('3')),
            ),
            app, "main",
        )!!
        val parsed = assets.mapNotNull { ReleaseAsset.parse(it, app) }
        val appImage = UpdatePicker.pickDesktop(r, parsed, "0.2.9", "linux-x86_64", Nip82.APPIMAGE_MIME) as Pick.Update
        assertEquals(hex('2'), appImage.asset.id)
        val deb = UpdatePicker.pickDesktop(r, parsed, "0.3.0-rc2", "linux-x86_64", Nip82.DEB_MIME) as Pick.Update
        assertEquals(hex('1'), deb.asset.id)
        assertEquals(Pick.UpToDate, UpdatePicker.pickDesktop(r, parsed, "0.3.0", "linux-x86_64", Nip82.DEB_MIME))
        assertTrue((UpdatePicker.pickDesktop(r, parsed, "0.2.9", "linux-aarch64", Nip82.DEB_MIME) as Pick.Unusable).reason.contains("linux-aarch64"))
        // The Android picker ignores desktop files.
        assertTrue((UpdatePicker.pick(r, parsed, 2, listOf("arm64-v8a"), 34, setOf(cert)) as Pick.Update).asset.id == hex('3'))
    }

    private fun pick(vararg assets: JSONObject, installed: Long = 2, certs: Set<String> = setOf(cert), sdk: Int = 34): Pick {
        val r = Release.parse(release("0.3.0", assets.first().getString("id")), app, "main")!!
        return UpdatePicker.pick(r, assets.mapNotNull { ReleaseAsset.parse(it, app) }, installed, listOf("arm64-v8a", "armeabi-v7a"), sdk, certs)
    }

    @Test fun picking() {
        assertTrue(pick(asset(hex('1'), 3)) is Pick.Update)
        assertEquals(Pick.UpToDate, pick(asset(hex('1'), 2)))
        assertTrue((pick(asset(hex('1'), 3, abi = "android-x86_64")) as Pick.Unusable).reason.contains("processor"))
        assertTrue((pick(asset(hex('1'), 3, minSdk = 36)) as Pick.Unusable).reason.contains("Android version"))
        assertTrue((pick(asset(hex('1'), 3), certs = setOf("c".repeat(64))) as Pick.Unusable).reason.contains("key"))
        assertTrue((pick(asset(hex('1'), 3, minAllowed = 3)) as Pick.Update).required)
        assertTrue(!(pick(asset(hex('1'), 3, minAllowed = 2)) as Pick.Update).required)
    }
}
