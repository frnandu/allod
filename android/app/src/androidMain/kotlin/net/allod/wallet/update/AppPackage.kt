package net.allod.wallet.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import java.io.File
import java.security.MessageDigest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import me.allod.BuildConfig
import net.allod.wallet.Context
import net.allod.wallet.Wallets
import net.allod.wallet.pay.toHex

/**
 * Android's side of in-app updates: the APK must be this app, have the signed version code and
 * the installed app's signing certificate. Android's package installer then checks the
 * signature again and asks the user to confirm.
 */
actual object AppPackage {
    private const val ACTION_INSTALLED = "net.allod.wallet.UPDATE_STATUS"

    actual val updatesSupported = true
    actual val versionCode: Long get() = BuildConfig.VERSION_CODE.toLong()
    actual val versionName: String get() = BuildConfig.VERSION_NAME
    private val abis: List<String> get() = Build.SUPPORTED_ABIS.toList()
    private val sdk: Int get() = Build.VERSION.SDK_INT

    actual val installingText = "Android is installing the update; the app restarts when it is done."
    actual val trustText = "Releases are Nostr events (NIP-82, as used by Zapstore) signed by the Allod release key. " +
        "The download must match the signed hash and be signed with the same key as this app; Android checks it again before installing."

    /** The APK for this phone's ABIs and API level, signed with the installed app's key. */
    actual fun pick(ctx: Context, release: Release, assets: List<ReleaseAsset>): Pick =
        UpdatePicker.pick(release, assets, versionCode, abis, sdk, installedCerts(ctx))

    /** SHA-256 of the installed app's signing certificate(s), lowercase hex. */
    private fun installedCerts(ctx: Context): Set<String> = certsOf(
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

    actual fun canInstall(ctx: Context) = ctx.packageManager.canRequestPackageInstalls()

    /** Android's switch for "allow from this source", for this app. */
    actual fun openInstallPermission(ctx: Context) {
        ctx.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}")))
    }

    actual fun cacheDir(ctx: Context): File = ctx.cacheDir

    actual fun verify(ctx: Context, file: File, update: Pick.Update) {
        val apk = file
        val a = update.asset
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

    actual suspend fun install(ctx: Context, file: File): Unit = withContext(Dispatchers.IO) {
        val apk = file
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
        val state = Updater.state
        val update = (state.value as? Updater.State.Installing)?.update
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) else intent.getParcelableExtra(Intent.EXTRA_INTENT))
                confirm?.let { ctx.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            // The new version replaces this process; nothing more to do.
            PackageInstaller.STATUS_SUCCESS -> {}
            PackageInstaller.STATUS_FAILURE_ABORTED -> state.value = update?.let { Updater.State.Available(it) } ?: Updater.State.Idle
            else -> {
                val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "status $status"
                Wallets.log("Update not installed: $msg")
                state.value = Updater.State.Failed("Not installed: $msg", update)
            }
        }
    }
}

/** Android's installer reports here: a confirmation to show, success or failure. */
class InstallStatusReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = AppPackage.onInstallStatus(context, intent)
}
