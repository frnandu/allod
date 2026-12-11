package net.allod.wallet.update

import java.io.File
import net.allod.wallet.Context
import net.allod.wallet.DesktopContext
import net.allod.wallet.desktop.BuildInfo

/**
 * The desktop app is installed by the system's package manager (a .deb, .rpm or AppImage), so
 * it does not update itself: [updatesSupported] is false and Updates is not offered.
 */
actual object AppPackage {
    actual val updatesSupported = false
    actual val versionCode: Long get() = BuildInfo.VERSION_CODE
    actual val versionName: String get() = BuildInfo.VERSION_NAME
    actual val abis: List<String> get() = listOf(System.getProperty("os.arch"))
    actual val sdk: Int get() = 0

    actual fun installedCerts(ctx: Context): Set<String> = emptySet()
    actual fun canInstall(ctx: Context) = false
    actual fun openInstallPermission(ctx: Context) {}
    actual fun cacheDir(ctx: Context): File = DesktopContext.cacheDir

    actual fun verify(ctx: Context, apk: File, a: ApkAsset) {
        throw UnsupportedOperationException("Updates come from the system's package manager")
    }

    actual suspend fun install(ctx: Context, apk: File) {
        throw UnsupportedOperationException("Updates come from the system's package manager")
    }
}
