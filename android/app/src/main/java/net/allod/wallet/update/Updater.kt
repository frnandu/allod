package net.allod.wallet.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.withContext
import net.allod.wallet.BuildConfig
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
 * Allod release key count; the APK must hash to the signed `x`, be this app, have the signed
 * version code and the installed app's signing certificate. Android's package installer then
 * checks the signature again and asks the user to confirm.
 */
object Updater {
    /** The package name (`me.allod`), which is also the NIP-82 app identifier. */
    val APP_ID: String = BuildConfig.APPLICATION_ID

    /** The Allod release key (npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7), as in allod-core's release.rs. */
    const val PUBLISHER = "db4f2edcc9570a9bab7fe27bd8da5785e65d3b67c8098b78852a7646fb527126"
    const val CHANNEL = "main"

    val RELAYS = listOf("wss://relay.zapstore.dev", "wss://relay.ditto.pub", "wss://relay.primal.net", "wss://relay.ngit.dev", "wss://nos.lol")

    /** Blossom servers asked for `/<sha256>` after the asset's own URLs. */
    val BLOSSOM = listOf("https://cdn.zapstore.dev", "https://blossom.primal.net", "https://blossom.ditto.pub", "https://blossom.yakihonne.com")

    private const val PREFS = "updates"
    private const val CHECK_EVERY_MS = 12 * 3600_000L
    private const val ACTION_INSTALLED = "net.allod.wallet.UPDATE_STATUS"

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

    private fun prefs(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** Shown once after the app was updated: the new version and its release notes, if known. */
    data class WhatsNew(val version: String, val notes: String?)

    val whatsNew = MutableStateFlow<WhatsNew?>(null)

    fun load(ctx: Context) {
        val p = prefs(ctx)
        autoCheck.value = p.getBoolean("auto", true)
        // An update (from here, Zapstore or elsewhere) is a higher version code than last run;
        // a fresh install (nothing seen yet) shows nothing.
        val seen = p.getLong("seen_code", 0)
        val current = BuildConfig.VERSION_CODE.toLong()
        if (seen in 1 until current) {
            val notes = if (p.getLong("pending_code", 0) == current) p.getString("pending_notes", null) else null
            whatsNew.value = WhatsNew(BuildConfig.VERSION_NAME, notes)
        }
        if (seen != current) p.edit().putLong("seen_code", current).remove("pending_code").remove("pending_notes").apply()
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
        if (!autoCheck.value) return
        if (System.currentTimeMillis() - prefs(ctx).getLong("checked_at", 0) < CHECK_EVERY_MS) return
        check(ctx)
    }

    /** Asks the relays for the newest release and decides whether it is an update for this phone. */
    suspend fun check(ctx: Context) {
        val s = state.value
        if (s is State.Checking || s is State.Downloading || s is State.Installing) return
        state.value = State.Checking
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
                .mapNotNull { ApkAsset.parse(it, APP_ID) }
            UpdatePicker.pick(
                newest,
                assets,
                installedCode = BuildConfig.VERSION_CODE.toLong(),
                abis = Build.SUPPORTED_ABIS.toList(),
                sdk = Build.VERSION.SDK_INT,
                installedCerts = installedCerts(ctx),
            )
        } finally {
            runCatching { client.shutdown() }
        }
    }

    /** Events of `kind` by the release key with a valid id and signature, as JSON; relays are not trusted. */
    private fun trusted(events: List<rust.nostr.sdk.Event>, kind: Int): List<JSONObject> =
        events.filter { it.verify() && it.author().toHex() == PUBLISHER && it.kind().asU16().toInt() == kind }
            .map { JSONObject(it.asJson()) }

    /** SHA-256 of the installed app's signing certificate(s), lowercase hex. */
    fun installedCerts(ctx: Context): Set<String> = certsOf(
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            ctx.packageManager.getPackageInfo(ctx.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        } else {
            @Suppress("DEPRECATION")
            ctx.packageManager.getPackageInfo(ctx.packageName, PackageManager.GET_SIGNATURES)
        },
    )

    private fun certsOf(info: PackageInfo?): Set<String> {
        if (info == null) return emptySet()
        val sigs = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val si = info.signingInfo ?: return emptySet()
            if (si.hasMultipleSigners()) si.apkContentsSigners else si.signingCertificateHistory
        } else {
            @Suppress("DEPRECATION")
            info.signatures
        }
        return sigs.orEmpty().map { MessageDigest.getInstance("SHA-256").digest(it.toByteArray()).toHex() }.toSet()
    }

    fun canInstall(ctx: Context) = ctx.packageManager.canRequestPackageInstalls()

    /** Android's switch for "allow from this source", for this app. */
    fun permissionIntent(ctx: Context) =
        Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}"))

    /** Downloads, checks and hands the APK to Android's installer. */
    suspend fun downloadAndInstall(ctx: Context, u: Pick.Update) {
        val s = state.value
        if (s is State.Downloading || s is State.Installing) return
        if (!canInstall(ctx)) {
            state.value = State.NeedsPermission(u)
            return
        }
        try {
            val apk = download(ctx, u)
            verifyApk(ctx, apk, u.asset)
            state.value = State.Installing(u)
            // For the "what's new" sheet once the new version starts.
            prefs(ctx).edit().putLong("pending_code", u.asset.versionCode).putString("pending_notes", u.release.notes).commit()
            install(ctx, apk)
        } catch (e: Exception) {
            Wallets.log("Update failed: ${e.message}")
            state.value = State.Failed(e.message ?: e.javaClass.simpleName, u)
        }
    }

    private suspend fun download(ctx: Context, u: Pick.Update): File = withContext(Dispatchers.IO) {
        val a = u.asset
        val dir = File(ctx.cacheDir, "updates").apply { mkdirs() }
        // Only the one being fetched stays.
        dir.listFiles()?.filter { it.name != "${a.sha256}.apk" }?.forEach { it.delete() }
        val out = File(dir, "${a.sha256}.apk")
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

    private fun sha256(f: File): String {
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

    /** The file must be this app, with the signed version code and (where Android tells) the same key. */
    private fun verifyApk(ctx: Context, apk: File, a: ApkAsset) {
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) PackageManager.GET_SIGNING_CERTIFICATES else 0
        val info = ctx.packageManager.getPackageArchiveInfo(apk.path, flags)
            ?: throw IllegalStateException("The download is not an Android app")
        if (info.packageName != ctx.packageName) throw IllegalStateException("The download is another app (${info.packageName})")
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()
        if (code != a.versionCode) throw IllegalStateException("The download's version code ($code) is not the release's (${a.versionCode})")
        val certs = certsOf(info)
        if (certs.isNotEmpty() && certs.none { it in installedCerts(ctx) }) {
            throw IllegalStateException("The download is signed with another key")
        }
    }

    private suspend fun install(ctx: Context, apk: File) = withContext(Dispatchers.IO) {
        val installer = ctx.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(ctx.packageName)
            setSize(apk.length())
            // Updates of an app this app installed itself may go through without a prompt.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        val id = installer.createSession(params)
        installer.openSession(id).use { session ->
            session.openWrite("base.apk", 0, apk.length()).use { out ->
                apk.inputStream().use { it.copyTo(out) }
                session.fsync(out)
            }
            val intent = Intent(ctx, InstallStatusReceiver::class.java).setAction(ACTION_INSTALLED)
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0)
            session.commit(PendingIntent.getBroadcast(ctx, id, intent, flags).intentSender)
        }
    }

    internal fun onInstallStatus(ctx: Context, intent: Intent) {
        val update = (state.value as? State.Installing)?.update
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) else intent.getParcelableExtra(Intent.EXTRA_INTENT))
                confirm?.let { ctx.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            // The new version replaces this process; nothing more to do.
            PackageInstaller.STATUS_SUCCESS -> {}
            PackageInstaller.STATUS_FAILURE_ABORTED -> state.value = update?.let { State.Available(it) } ?: State.Idle
            else -> {
                val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "status $status"
                Wallets.log("Update not installed: $msg")
                state.value = State.Failed("Not installed: $msg", update)
            }
        }
    }
}

/** Android's installer reports here: a confirmation to show, success or failure. */
class InstallStatusReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = Updater.onInstallStatus(context, intent)
}
