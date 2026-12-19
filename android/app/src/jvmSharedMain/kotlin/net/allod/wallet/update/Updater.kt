package net.allod.wallet.update

import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.withContext
import net.allod.wallet.Context
import net.allod.wallet.prefs
import net.allod.wallet.Wallets
import net.allod.wallet.pay.toHex
import org.json.JSONObject
import rust.nostr.sdk.Alphabet
import rust.nostr.sdk.ClientBuilder
import rust.nostr.sdk.EventId
import rust.nostr.sdk.Filter
import rust.nostr.sdk.Kind
import rust.nostr.sdk.PublicKey
import rust.nostr.sdk.RelayUrl
import rust.nostr.sdk.SingleLetterTag

/**
 * In-app updates from NIP-82 releases (the events Zapstore uses). Only events signed by the
 * Allod release key count, and the download must hash to the signed `x`. On Android the APK
 * must also be this app, with the signed version code and the installed app's signing
 * certificate; Android's package installer then checks the signature again and asks the user to
 * confirm. On the desktop an AppImage replaces itself and a Debian package goes to the system's
 * package manager ([AppPackage]).
 */
object Updater {
    /** The NIP-82 app identifier: the release package name, also in debug builds (`me.allod.debug`). */
    const val APP_ID = "me.allod"

    /** The Allod release key (npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7), as in allod-core's release.rs. */
    const val PUBLISHER = "db4f2edcc9570a9bab7fe27bd8da5785e65d3b67c8098b78852a7646fb527126"
    const val CHANNEL = "main"

    val RELAYS = listOf("wss://relay.zapstore.dev", "wss://relay.ditto.pub", "wss://relay.primal.net", "wss://relay.ngit.dev", "wss://nos.lol")

    /** Blossom servers asked for `/<sha256>` after the asset's own URLs. */
    val BLOSSOM = listOf("https://cdn.zapstore.dev", "https://blossom.primal.net", "https://blossom.ditto.pub", "https://blossom.yakihonne.com")

    private const val PREFS = "updates"
    private const val CHECK_EVERY_MS = 12 * 3600_000L

    sealed interface State {
        data object Idle : State
        data object Checking : State
        data class UpToDate(val checkedAt: Long) : State
        data class Available(val update: Pick.Update) : State
        data class Unusable(val version: String, val reason: String) : State

        /** `done`/`total` in bytes; total null when unknown. */
        data class Downloading(val update: Pick.Update, val done: Long, val total: Long?) : State
        data class Installing(val update: Pick.Update) : State

        /** The phone must allow this app to install apps first (Android's per-app switch). */
        data class NeedsPermission(val update: Pick.Update) : State
        data class Failed(val message: String, val update: Pick.Update?) : State
    }

    val state = MutableStateFlow<State>(State.Idle)
    val autoCheck = MutableStateFlow(true)

    private fun prefs(ctx: Context) = ctx.prefs(PREFS)

    /** Shown once after the app was updated: the new version and its release notes, if known. */
    data class WhatsNew(val version: String, val notes: String?)

    val whatsNew = MutableStateFlow<WhatsNew?>(null)

    fun load(ctx: Context) {
        val p = prefs(ctx)
        if (!AppPackage.updatesSupported) autoCheck.value = false
        if (AppPackage.updatesSupported) autoCheck.value = p.getBoolean("auto", true)
        // An update (from here, Zapstore or elsewhere) is a higher version code than last run;
        // a fresh install (nothing seen yet) shows nothing.
        val seen = p.getLong("seen_code", 0)
        val current = AppPackage.versionCode
        if (seen in 1 until current) {
            val notes = if (p.getString("pending_version", null) == AppPackage.versionName) p.getString("pending_notes", null) else null
            whatsNew.value = WhatsNew(AppPackage.versionName, notes)
        }
        if (seen != current) p.edit().putLong("seen_code", current).remove("pending_version").remove("pending_notes").apply()
    }

    /** Release notes of `version` from the relays, for updates installed elsewhere. */
    suspend fun notesFor(version: String): String? = withContext(Dispatchers.IO) {
        runCatching {
            val client = ClientBuilder().build()
            try {
                for (r in RELAYS) runCatching { client.addRelay(RelayUrl.parse(r)) }
                client.connect()
                val filter = Filter()
                    .kind(Kind(Nip82.KIND_RELEASE.toUShort()))
                    .author(PublicKey.parse(PUBLISHER))
                    .identifier("$APP_ID@$version")
                trusted(client.fetchEvents(filter, Duration.ofSeconds(10)).toVec(), Nip82.KIND_RELEASE)
                    .mapNotNull { Release.parse(it, APP_ID, CHANNEL) }
                    .maxByOrNull { it.releasedAt }?.notes
            } finally {
                runCatching { client.shutdown() }
            }
        }.getOrNull()
    }

    fun setAutoCheck(ctx: Context, on: Boolean) {
        autoCheck.value = on
        prefs(ctx).edit().putBoolean("auto", on).apply()
    }

    /** On app start: checks when automatic checks are on and the last one is over 12 h old. */
    suspend fun checkIfDue(ctx: Context) {
        if (!AppPackage.updatesSupported || !autoCheck.value) return
        if (System.currentTimeMillis() - prefs(ctx).getLong("checked_at", 0) < CHECK_EVERY_MS) return
        check(ctx)
    }

    /** Asks the relays for the newest release and decides whether it is an update for this device. */
    suspend fun check(ctx: Context) {
        val s = state.value
        if (s is State.Checking || s is State.Downloading || s is State.Installing) return
        if (!state.compareAndSet(s, State.Checking)) return
        state.value = try {
            val result = when (val pick = find(ctx)) {
                is Pick.Update -> State.Available(pick)
                Pick.UpToDate -> State.UpToDate(System.currentTimeMillis())
                is Pick.Unusable -> State.Unusable(pick.release.version, pick.reason)
            }
            prefs(ctx).edit().putLong("checked_at", System.currentTimeMillis()).apply()
            result
        } catch (e: Exception) {
            Wallets.log("Update check failed: ${e.message}")
            State.Failed("Could not check for updates: ${e.message ?: e.javaClass.simpleName}", null)
        }
    }

    private suspend fun find(ctx: Context): Pick = withContext(Dispatchers.IO) {
        val publisher = PublicKey.parse(PUBLISHER)
        val client = ClientBuilder().build()
        try {
            for (r in RELAYS) runCatching { client.addRelay(RelayUrl.parse(r)) }
            client.connect()
            val releaseFilter = Filter()
                .kind(Kind(Nip82.KIND_RELEASE.toUShort()))
                .author(publisher)
                .customTag(SingleLetterTag.lowercase(Alphabet.I), APP_ID)
            val releases = trusted(client.fetchEvents(releaseFilter, Duration.ofSeconds(10)).toVec(), Nip82.KIND_RELEASE)
                .mapNotNull { Release.parse(it, APP_ID, CHANNEL) }
            val newest = Release.newest(releases) ?: return@withContext Pick.UpToDate
            val assetFilter = Filter()
                .kind(Kind(Nip82.KIND_ASSET.toUShort()))
                .author(publisher)
                .ids(newest.assetIds.map { EventId.parse(it) })
            val assets = trusted(client.fetchEvents(assetFilter, Duration.ofSeconds(10)).toVec(), Nip82.KIND_ASSET)
                .mapNotNull { ReleaseAsset.parse(it, APP_ID) }
            AppPackage.pick(ctx, newest, assets)
        } finally {
            runCatching { client.shutdown() }
        }
    }

    /** Events of `kind` by the release key with a valid id and signature, as JSON; relays are not trusted. */
    private fun trusted(events: List<rust.nostr.sdk.Event>, kind: Int): List<JSONObject> =
        events.filter { it.verify() && it.author().toHex() == PUBLISHER && it.kind().asU16().toInt() == kind }
            .map { JSONObject(it.asJson()) }

    fun canInstall(ctx: Context) = AppPackage.canInstall(ctx)

    /**
     * Claims the one download, before anything is fetched: the screen reacts to the tap at once
     * (connecting can take many seconds) and a second tap finds it taken. False when there is
     * nothing to do now: busy already, or the phone must allow installs first.
     */
    internal fun begin(u: Pick.Update, allowed: Boolean): Boolean {
        val next = if (allowed) State.Downloading(u, 0, u.asset.size) else State.NeedsPermission(u)
        while (true) {
            val s = state.value
            if (s is State.Checking || s is State.Downloading || s is State.Installing) return false
            if (state.compareAndSet(s, next)) return allowed
        }
    }

    /** Downloads, checks and installs the update (Android's installer, or [AppPackage] on the desktop). */
    suspend fun downloadAndInstall(ctx: Context, u: Pick.Update) {
        if (!begin(u, canInstall(ctx))) return
        try {
            val file = download(ctx, u)
            AppPackage.verify(ctx, file, u)
            state.value = State.Installing(u)
            // For the "what's new" sheet once the new version starts.
            prefs(ctx).edit().putString("pending_version", u.release.version).putString("pending_notes", u.release.notes).commit()
            AppPackage.install(ctx, file)
        } catch (e: Exception) {
            Wallets.log("Update failed: ${e.message}")
            state.value = State.Failed(e.message ?: e.javaClass.simpleName, u)
        }
    }

    private suspend fun download(ctx: Context, u: Pick.Update): File = withContext(Dispatchers.IO) {
        val a = u.asset
        val dir = File(AppPackage.cacheDir(ctx), "updates").apply { mkdirs() }
        // Only the one being fetched stays.
        val name = "${a.sha256}.${a.extension}"
        dir.listFiles()?.filter { it.name != name }?.forEach { it.delete() }
        val out = File(dir, name)
        if (out.exists() && sha256(out) == a.sha256) return@withContext out
        val urls = (a.urls + BLOSSOM.map { "$it/${a.sha256}" }).distinct()
        var last: Exception? = null
        for (url in urls) {
            try {
                fetch(url, out, u)
                val got = sha256(out)
                if (got != a.sha256) throw IllegalStateException("$url served a file with another hash")
                return@withContext out
            } catch (e: Exception) {
                last = e
                out.delete()
            }
        }
        throw IllegalStateException("Download failed: ${last?.message}", last)
    }

    private fun fetch(url: String, out: File, u: Pick.Update) {
        // Another server starts from nothing again.
        state.value = State.Downloading(u, 0, u.asset.size)
        val max = (u.asset.size ?: 200L * 1024 * 1024) + 1
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 30_000
        try {
            if (conn.responseCode !in 200..299) throw IllegalStateException("HTTP ${conn.responseCode} from ${URL(url).host}")
            val total = u.asset.size ?: conn.contentLengthLong.takeIf { it > 0 }
            var done = 0L
            var shown = 0L
            conn.inputStream.use { input ->
                out.outputStream().use { o ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        done += n
                        if (done > max) throw IllegalStateException("bigger than announced")
                        o.write(buf, 0, n)
                        if (done - shown > 256 * 1024) {
                            shown = done
                            state.value = State.Downloading(u, done, total)
                        }
                    }
                }
            }
            if (u.asset.size != null && done != u.asset.size) throw IllegalStateException("size differs from the release")
        } finally {
            conn.disconnect()
        }
    }

    internal fun sha256(f: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { input ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().toHex()
    }
}

/**
 * The installed app package and how an update is put in place. Android: the APK installer.
 * Desktop: an AppImage replaces its own file, a Debian package is installed with the system's
 * package manager; a copy installed any other way (or run from Gradle) does not update itself.
 */
expect object AppPackage {
    val updatesSupported: Boolean
    val versionCode: Long
    val versionName: String

    /** What the update screen says while [install] runs, and how updates are checked. */
    val installingText: String
    val trustText: String

    /** The file of `release` this device can take, or why none fits. */
    fun pick(ctx: Context, release: Release, assets: List<ReleaseAsset>): Pick
    fun canInstall(ctx: Context): Boolean

    /** Opens the system's "allow installs from this app" switch. */
    fun openInstallPermission(ctx: Context)
    fun cacheDir(ctx: Context): File

    /** The downloaded file (already matching the signed hash) must be this app, as the release says. */
    fun verify(ctx: Context, file: File, update: Pick.Update)

    /** Installs the checked file; the result arrives in [Updater.state] or the app restarts. */
    suspend fun install(ctx: Context, file: File)
}
