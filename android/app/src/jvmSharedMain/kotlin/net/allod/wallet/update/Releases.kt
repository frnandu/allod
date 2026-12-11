package net.allod.wallet.update

import org.json.JSONObject

/**
 * NIP-82 (software applications, nips#2526) as far as updating this app goes: kind 30063
 * releases point at kind 3063 assets. Every asset carries the file's sha256 (`x`), MIME type
 * (`m`) and platforms (`f`); an Android asset also its `version_code`, minimum API level and
 * signing certificate hashes. The desktop app comes as a Debian package and an AppImage
 * (platforms `linux-x86_64`, `linux-aarch64`).
 *
 * Everything here works on events whose signature and author were already checked; it only
 * decides which release and which file fit this device.
 */
object Nip82 {
    const val KIND_APP = 32267
    const val KIND_RELEASE = 30063
    const val KIND_ASSET = 3063
    const val APK_MIME = "application/vnd.android.package-archive"
    const val DEB_MIME = "application/vnd.debian.binary-package"
    const val APPIMAGE_MIME = "application/vnd.appimage"

    fun tags(e: JSONObject, name: String): List<String> {
        val arr = e.optJSONArray("tags") ?: return emptyList()
        return (0 until arr.length()).mapNotNull { i ->
            val t = arr.optJSONArray(i) ?: return@mapNotNull null
            if (t.length() >= 2 && t.optString(0) == name) t.optString(1) else null
        }
    }

    fun tag(e: JSONObject, name: String): String? = tags(e, name).firstOrNull()
}

/** A release of this app (kind 30063). */
data class Release(
    val id: String,
    val version: String,
    val channel: String,
    val notes: String,
    val releasedAt: Long,
    val assetIds: List<String>,
) {
    companion object {
        /** A release of `appId` in `channel`, or null when the event is not one (spec: `d` = `i@version`). */
        fun parse(e: JSONObject, appId: String, channel: String): Release? {
            if (e.optInt("kind") != Nip82.KIND_RELEASE) return null
            val version = Nip82.tag(e, "version") ?: return null
            if (Nip82.tag(e, "i") != appId) return null
            if (Nip82.tag(e, "d") != "$appId@$version") return null
            if (channel !in Nip82.tags(e, "c")) return null
            val ids = Nip82.tags(e, "e").filter { it.length == 64 && it.all { c -> c in '0'..'9' || c in 'a'..'f' } }
            if (ids.isEmpty()) return null
            return Release(e.optString("id"), version, channel, e.optString("content"), e.optLong("created_at"), ids)
        }

        /** The newest release by version (Appendix D), ties by release date. */
        fun newest(releases: List<Release>): Release? =
            releases.maxWithOrNull(compareBy<Release, String>(Versions::compare) { it.version }.thenBy { it.releasedAt })
    }
}

/** One file of a release (kind 3063): an APK, a Debian package or an AppImage. */
data class ReleaseAsset(
    val id: String,
    val sha256: String,
    val mime: String,
    /** Android only: required there, and absent from desktop packages. */
    val versionCode: Long?,
    val version: String,
    val urls: List<String>,
    val size: Long?,
    val platforms: List<String>,
    val minSdk: Int?,
    val certHashes: Set<String>,
    val minAllowedVersionCode: Long?,
    val variant: String?,
) {
    /** File name extension of the download, as installers expect it. */
    val extension: String
        get() = when (mime) {
            Nip82.DEB_MIME -> "deb"
            Nip82.APPIMAGE_MIME -> "AppImage"
            else -> "apk"
        }

    companion object {
        private val HEX64 = Regex("^[0-9a-f]{64}$")
        private val MIMES = setOf(Nip82.APK_MIME, Nip82.DEB_MIME, Nip82.APPIMAGE_MIME)

        /** An asset of `appId` this app can install, or null for anything else (other app, MIME type, missing fields). */
        fun parse(e: JSONObject, appId: String): ReleaseAsset? {
            if (e.optInt("kind") != Nip82.KIND_ASSET) return null
            if (Nip82.tag(e, "i") != appId) return null
            val mime = Nip82.tag(e, "m")?.takeIf { it in MIMES } ?: return null
            val x = Nip82.tag(e, "x")?.lowercase()?.takeIf { HEX64.matches(it) } ?: return null
            val code = Nip82.tag(e, "version_code")?.toLongOrNull()
            val certs = Nip82.tags(e, "apk_certificate_hash").map { it.lowercase().replace(":", "") }.filter { HEX64.matches(it) }.toSet()
            // Required for APKs.
            if (mime == Nip82.APK_MIME && (code == null || certs.isEmpty())) return null
            return ReleaseAsset(
                id = e.optString("id"),
                sha256 = x,
                mime = mime,
                versionCode = code,
                version = Nip82.tag(e, "version").orEmpty(),
                // Plain https only; Blossom servers are tried after these.
                urls = Nip82.tags(e, "url").filter { it.startsWith("https://") },
                size = Nip82.tag(e, "size")?.toLongOrNull()?.takeIf { it > 0 },
                platforms = Nip82.tags(e, "f"),
                minSdk = Nip82.tag(e, "min_platform_version")?.toIntOrNull(),
                certHashes = certs,
                minAllowedVersionCode = Nip82.tag(e, "min_allowed_version_code")?.toLongOrNull(),
                variant = Nip82.tag(e, "variant"),
            )
        }
    }
}

/** What the newest release means for the installed app. */
sealed interface Pick {
    data class Update(val release: Release, val asset: ReleaseAsset, val required: Boolean) : Pick
    data object UpToDate : Pick

    /** A newer release exists that this phone cannot take; `reason` says why. */
    data class Unusable(val release: Release, val reason: String) : Pick
}

object UpdatePicker {
    /**
     * Picks the APK of `release` for this phone: right ABI (`android-<abi>`), API level, and
     * signed with the installed app's certificate (Android refuses any other key anyway). Among
     * several, the highest version code, preferring no `variant`.
     */
    fun pick(
        release: Release,
        assets: List<ReleaseAsset>,
        installedCode: Long,
        abis: List<String>,
        sdk: Int,
        installedCerts: Set<String>,
    ): Pick {
        val mine = assets.filter { it.id in release.assetIds && it.mime == Nip82.APK_MIME }
        val newer = mine.filter { (it.versionCode ?: 0) > installedCode }
        if (newer.isEmpty()) return Pick.UpToDate
        val platforms = abis.map { "android-$it" }
        val forPhone = newer.filter { a -> a.platforms.any { it in platforms } }
        if (forPhone.isEmpty()) return Pick.Unusable(release, "no APK for this phone's processor (${abis.firstOrNull() ?: "unknown"})")
        val forSdk = forPhone.filter { (it.minSdk ?: 0) <= sdk }
        if (forSdk.isEmpty()) return Pick.Unusable(release, "needs a newer Android version (API ${forPhone.minOf { it.minSdk ?: 0 }})")
        val signed = forSdk.filter { a -> a.certHashes.any { it in installedCerts } }
        if (signed.isEmpty()) return Pick.Unusable(release, "signed with a different key than this installation (a debug or other build)")
        val best = signed.sortedWith(compareByDescending<ReleaseAsset> { it.versionCode }.thenBy { it.variant != null }).first()
        val required = mine.mapNotNull { it.minAllowedVersionCode }.maxOrNull()?.let { installedCode < it } ?: false
        return Pick.Update(release, best, required)
    }

    /**
     * Picks the desktop package of `release` for this computer: a newer version than
     * `installedVersion`, in the format this copy was installed from (`mime`: a Debian package
     * or an AppImage) and for its platform (`linux-x86_64`, ...). Desktop packages carry no
     * version code, so the release version decides.
     */
    fun pickDesktop(
        release: Release,
        assets: List<ReleaseAsset>,
        installedVersion: String,
        platform: String,
        mime: String,
    ): Pick {
        if (Versions.compare(release.version, installedVersion) <= 0) return Pick.UpToDate
        val format = if (mime == Nip82.DEB_MIME) "Debian package" else "AppImage"
        val mine = assets.filter { it.id in release.assetIds && it.mime == mime }
        val forPlatform = mine.filter { platform in it.platforms }
        if (forPlatform.isEmpty()) return Pick.Unusable(release, "there is no $format of it for $platform")
        return Pick.Update(release, forPlatform.sortedBy { it.variant != null }.first(), required = false)
    }
}

/** NIP-82 Appendix D: SemVer precedence where both sides are SemVer, else segment by segment. */
object Versions {
    private val SEMVER = Regex("""^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$""")
    private val PRE_ORDER = listOf("dev", "alpha", "beta", "rc")

    fun compare(a: String, b: String): Int {
        val sa = SEMVER.matchEntire(a)
        val sb = SEMVER.matchEntire(b)
        if (sa != null && sb != null) {
            for (i in 1..3) {
                val c = sa.groupValues[i].toBigInteger().compareTo(sb.groupValues[i].toBigInteger())
                if (c != 0) return c
            }
            val pa = sa.groupValues[4]
            val pb = sb.groupValues[4]
            return when {
                pa.isEmpty() && pb.isEmpty() -> 0
                pa.isEmpty() -> 1 // a release sorts after its pre-releases
                pb.isEmpty() -> -1
                else -> segments(pa, pb, preRelease = true)
            }
        }
        return segments(a.removePrefix("v"), b.removePrefix("v"), preRelease = false)
    }

    private fun segments(a: String, b: String, preRelease: Boolean): Int {
        val xs = a.split('.', '-', '_')
        val ys = b.split('.', '-', '_')
        for (i in 0 until maxOf(xs.size, ys.size)) {
            if (i >= xs.size) return -1 // missing < present
            if (i >= ys.size) return 1
            val c = segment(xs[i], ys[i], preRelease)
            if (c != 0) return c
        }
        return 0
    }

    private fun segment(x: String, y: String, preRelease: Boolean): Int {
        val nx = x.toBigIntegerOrNull()
        val ny = y.toBigIntegerOrNull()
        return when {
            nx != null && ny != null -> nx.compareTo(ny)
            nx != null -> -1 // numeric before alphanumeric
            ny != null -> 1
            else -> {
                val rx = rank(x, preRelease)
                val ry = rank(y, preRelease)
                if (rx != null && ry != null && rx.first != ry.first) rx.first.compareTo(ry.first)
                else x.lowercase().compareTo(y.lowercase())
            }
        }
    }

    /** dev < alpha < beta < rc, also with a number glued on ("rc1"). */
    private fun rank(s: String, preRelease: Boolean): Pair<Int, String>? {
        val l = s.lowercase()
        val i = PRE_ORDER.indexOfFirst { l.startsWith(it) }
        return if (i >= 0 || preRelease) (i to l) else null
    }
}
