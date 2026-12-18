package net.allod.wallet

import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.attribute.PosixFilePermissions
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import org.json.JSONArray
import org.json.JSONObject

/** The desktop has one context: the app's data folder. */
actual abstract class Context

object DesktopContext : Context() {
    /**
     * Settings and the encrypted wallet list: `$ALLOD_DESKTOP_DIR` (or the `allod.desktop.dir`
     * system property, for tests), else
     * `$XDG_CONFIG_HOME/allod`, else `~/.config/allod`.
     */
    val dir: File by lazy {
        val base = (System.getProperty("allod.desktop.dir") ?: System.getenv("ALLOD_DESKTOP_DIR"))?.takeIf { it.isNotBlank() }?.let(::File)
            ?: File(System.getenv("XDG_CONFIG_HOME")?.takeIf { it.isNotBlank() } ?: (System.getProperty("user.home") + "/.config"), "allod")
        base.apply { mkdirs() }.also { privateDir(it) }
    }

    /** Downloads and other files that may be deleted. */
    val cacheDir: File by lazy {
        val base = System.getenv("XDG_CACHE_HOME")?.takeIf { it.isNotBlank() } ?: (System.getProperty("user.home") + "/.cache")
        File(base, "allod").apply { mkdirs() }
    }
}

/** Owner-only permissions where the file system has them (Linux, macOS). */
internal fun privateDir(f: File) {
    runCatching { Files.setPosixFilePermissions(f.toPath(), PosixFilePermissions.fromString("rwx------")) }
}

internal fun privateFile(f: File) {
    runCatching { Files.setPosixFilePermissions(f.toPath(), PosixFilePermissions.fromString("rw-------")) }
}

/** Writes through a temporary file, so a crash never leaves half a file. */
internal fun writeAtomically(f: File, text: String) {
    val tmp = File(f.parentFile, ".${f.name}.tmp")
    tmp.writeText(text)
    privateFile(tmp)
    Files.move(tmp.toPath(), f.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
}

actual val LocalContext: ProvidableCompositionLocal<Context> = staticCompositionLocalOf { DesktopContext }

actual val appContext: Context get() = DesktopContext

actual val platformKind = PlatformKind.DESKTOP

actual fun platformLog(msg: String) {
    if (System.getenv("ALLOD_DEBUG") != null) System.err.println("Allod: $msg")
}

actual fun deviceName(): String =
    runCatching { java.net.InetAddress.getLocalHost().hostName }.getOrNull()?.takeIf { it.isNotBlank() } ?: "Desktop"

/** A JSON file per name in the data folder, kept in memory. */
private class FilePrefs(private val file: File) : Prefs {
    private val values: JSONObject = runCatching { JSONObject(file.readText()) }.getOrElse { JSONObject() }

    private fun <T> read(block: () -> T): T = synchronized(values) { block() }

    override fun getString(key: String, def: String?): String? = read { if (values.has(key) && !values.isNull(key)) values.optString(key) else def }
    override fun getBoolean(key: String, def: Boolean) = read { if (values.has(key)) values.optBoolean(key, def) else def }
    override fun getLong(key: String, def: Long) = read { if (values.has(key)) values.optLong(key, def) else def }
    override fun getInt(key: String, def: Int) = read { if (values.has(key)) values.optInt(key, def) else def }
    override fun getStringSet(key: String, def: Set<String>?): Set<String>? = read {
        values.optJSONArray(key)?.let { a -> (0 until a.length()).map(a::getString).toSet() } ?: def
    }

    override fun contains(key: String) = read { values.has(key) }

    override fun edit(): Prefs.Editor = Editor()

    private inner class Editor : Prefs.Editor {
        private val changes = mutableListOf<(JSONObject) -> Unit>()
        private var clear = false

        private fun add(change: (JSONObject) -> Unit) = apply { changes += change }

        override fun putString(key: String, value: String?) = add { if (value == null) it.remove(key) else it.put(key, value) }
        override fun putBoolean(key: String, value: Boolean) = add { it.put(key, value) }
        override fun putLong(key: String, value: Long) = add { it.put(key, value) }
        override fun putInt(key: String, value: Int) = add { it.put(key, value) }
        override fun putStringSet(key: String, value: Set<String>?) = add { if (value == null) it.remove(key) else it.put(key, JSONArray(value.toList())) }
        override fun remove(key: String) = add { it.remove(key) }
        override fun clear() = apply { clear = true }

        override fun apply() {
            commit()
        }

        override fun commit(): Boolean = synchronized(values) {
            if (clear) values.keySet().toList().forEach(values::remove)
            changes.forEach { it(values) }
            runCatching { writeAtomically(file, values.toString(2)) }
                .onFailure { platformLog("Could not save ${file.name}: ${it.message}") }
                .isSuccess
        }
    }
}

private val prefsByName = java.util.concurrent.ConcurrentHashMap<String, Prefs>()

actual fun Context.prefs(name: String): Prefs = prefsByName.getOrPut(name) {
    val dir = File(DesktopContext.dir, "prefs").apply { mkdirs() }
    privateDir(dir)
    FilePrefs(File(dir, "$name.json"))
}

/**
 * AES-256-GCM with a random key in `secret.key` in the data folder, readable only by the user.
 * This protects the wallet list from other users of the computer and from copies of the
 * settings without the key; anyone running as this user can read both. Full-disk encryption
 * and the screen lock are the owner's.
 */
actual object SecureStore {
    private const val PREFIX = "d1:"
    private val random = SecureRandom()

    private val keyFile get() = File(DesktopContext.dir, "secret.key")

    @Volatile
    private var cached: SecretKeySpec? = null

    private fun key(): SecretKeySpec = synchronized(this) {
        cached ?: run {
            val f = keyFile
            val bytes = if (f.exists()) {
                Base64.getDecoder().decode(f.readText().trim())
            } else {
                ByteArray(32).also(random::nextBytes).also { writeAtomically(f, Base64.getEncoder().encodeToString(it)) }
            }
            require(bytes.size == 32) { "secret.key is damaged" }
            SecretKeySpec(bytes, "AES").also { cached = it }
        }
    }

    actual fun encrypt(plain: String): String {
        val iv = ByteArray(12).also(random::nextBytes)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key(), GCMParameterSpec(128, iv))
        return PREFIX + Base64.getEncoder().encodeToString(iv + cipher.doFinal(plain.toByteArray(Charsets.UTF_8)))
    }

    actual fun decrypt(stored: String): String {
        if (!stored.startsWith(PREFIX)) throw IllegalArgumentException("unknown format")
        if (!keyFile.exists()) throw IllegalStateException("the encryption key is gone")
        val data = Base64.getDecoder().decode(stored.substring(PREFIX.length))
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data, 0, 12))
        return String(cipher.doFinal(data, 12, data.size - 12), Charsets.UTF_8)
    }

    actual fun isOld(stored: String) = false

    actual fun deleteOldKey() {}

    actual fun levelLabel(): String = "a key file only your user account can read (${keyFile.path})"
}

/** No system unlock prompt on the desktop (yet): the lock settings are not offered. */
actual object DeviceUnlock {
    actual fun available(ctx: Context) = false
    actual suspend fun authenticate(ctx: Context, title: String, subtitle: String?) = false
    actual fun elapsedMs(): Long = System.nanoTime() / 1_000_000
}

/** No UnifiedPush distributor on the desktop: balances refresh while the app is open. */
actual object PushDistributors {
    actual val supported = false
    actual fun list(c: Context): List<String> = emptyList()
    actual fun label(c: Context, pkg: String) = pkg
    actual fun saved(c: Context): String? = null
    actual fun save(c: Context, pkg: String) {}
    actual fun acked(c: Context): String? = null
    actual fun register(c: Context, instance: String, vapid: String) {}
    actual fun unregister(c: Context, instance: String?) {}
}

/** Desktop notifications through `notify-send` (freedesktop), when installed. */
actual object Notifier {
    actual fun showPayment(ctx: Context, walletId: String, payload: JSONObject) {
        val (title, body) = paymentNotificationText(walletId, payload)
        runCatching {
            ProcessBuilder("notify-send", "--app-name=Allod", title, body).redirectErrorStream(true).start()
        }.onFailure { Wallets.log("Notification not shown: ${it.message}") }
    }
}

actual fun simCountry(): String? = null
