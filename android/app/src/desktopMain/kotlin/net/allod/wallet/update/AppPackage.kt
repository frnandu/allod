package net.allod.wallet.update

import java.io.File
import java.nio.file.AccessDeniedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import kotlin.system.exitProcess
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import net.allod.wallet.Context
import net.allod.wallet.DesktopContext
import net.allod.wallet.desktop.BuildInfo

/**
 * The desktop app updates the way it was installed. An AppImage (`$APPIMAGE`) downloads the new
 * one and swaps its own file. A Debian package (dpkg lists the running launcher as package
 * `allod`) hands the new .deb to dpkg through pkexec, which asks for the owner's password.
 * Either way the app then starts the new version and quits. Any other copy (an .rpm, a build
 * run from Gradle) does not update itself: [updatesSupported] is false and Updates is not offered.
 */
actual object AppPackage {
    /** How this copy was installed. */
    sealed interface Kind {
        data class AppImage(val file: File) : Kind
        data class Deb(val launcher: File) : Kind
        data object Other : Kind
    }

    private const val DEB_PACKAGE = "allod"
    private const val DEB_LIST = "/var/lib/dpkg/info/$DEB_PACKAGE.list"

    val kind: Kind by lazy { detect(System.getenv("APPIMAGE"), System.getProperty("jpackage.app-path"), File(DEB_LIST)) }

    /** NIP-82 platform of this computer, or null when no package is built for it. */
    private val platform: String? by lazy { platform(System.getProperty("os.name").orEmpty(), System.getProperty("os.arch").orEmpty()) }

    actual val updatesSupported: Boolean get() = kind != Kind.Other && platform != null
    actual val versionCode: Long get() = BuildInfo.VERSION_CODE
    actual val versionName: String get() = BuildInfo.VERSION_NAME

    actual val installingText: String
        get() = when (kind) {
            is Kind.Deb -> "Installing with the system's package manager: enter your password when asked. Allod restarts when it is done."
            else -> "Replacing the AppImage; Allod restarts when it is done."
        }

    actual val trustText: String
        get() = "Releases are Nostr events (NIP-82) signed by the Allod release key. The download must match the signed hash; " +
            when (val k = kind) {
                is Kind.Deb -> "the package manager (dpkg) then installs it, after your password."
                is Kind.AppImage -> "it then replaces this AppImage (${k.file.path})."
                Kind.Other -> "this copy was not installed from a release package, so it does not update itself."
            }

    actual fun pick(ctx: Context, release: Release, assets: List<ReleaseAsset>): Pick {
        val p = platform ?: return Pick.UpToDate
        val mime = when (kind) {
            is Kind.AppImage -> Nip82.APPIMAGE_MIME
            is Kind.Deb -> Nip82.DEB_MIME
            Kind.Other -> return Pick.UpToDate
        }
        return UpdatePicker.pickDesktop(release, assets, versionName, p, mime)
    }

    actual fun canInstall(ctx: Context) = true
    actual fun openInstallPermission(ctx: Context) {}
    actual fun cacheDir(ctx: Context): File = DesktopContext.cacheDir

    actual fun verify(ctx: Context, file: File, update: Pick.Update) {
        when (kind) {
            is Kind.AppImage -> if (!isAppImage(file.inputStream().use { it.readNBytes(11) })) {
                throw IllegalStateException("The download is not an AppImage")
            }
            is Kind.Deb -> {
                val out = run(listOf("dpkg-deb", "--field", file.path, "Package", "Version"))
                if (out.code != 0) throw IllegalStateException("The download is not a Debian package: ${out.lastLine}")
                val fields = debFields(out.text)
                if (fields["Package"] != DEB_PACKAGE) throw IllegalStateException("The download is another package (${fields["Package"]})")
                val want = debVersion(update.release.version)
                if (debUpstream(fields["Version"].orEmpty()) != want) {
                    throw IllegalStateException("The download is version ${fields["Version"]}, not the release's ($want)")
                }
            }
            Kind.Other -> throw IllegalStateException("This copy does not update itself")
        }
    }

    actual suspend fun install(ctx: Context, file: File) {
        val restart = withContext(Dispatchers.IO) {
            when (val k = kind) {
                is Kind.AppImage -> {
                    replaceAppImage(file, k.file)
                    k.file
                }
                is Kind.Deb -> {
                    installDeb(file)
                    k.launcher
                }
                Kind.Other -> throw IllegalStateException("This copy does not update itself")
            }
        }
        // The new version starts on its own; this one quits. Java leaves the child running.
        ProcessBuilder(restart.path)
            .redirectOutput(ProcessBuilder.Redirect.DISCARD)
            .redirectError(ProcessBuilder.Redirect.DISCARD)
            .start()
        exitProcess(0)
    }

    /**
     * Swaps the AppImage in one rename next to it, so a failure leaves the old one whole. The
     * running copy keeps its mounted image; the next start runs the new file.
     */
    private fun replaceAppImage(download: File, target: File) {
        val tmp = File(target.parentFile, ".${target.name}.update")
        try {
            download.copyTo(tmp, overwrite = true)
            tmp.setExecutable(true, false)
            Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        } catch (e: Exception) {
            tmp.delete()
            if (e is AccessDeniedException || !target.parentFile.canWrite()) {
                throw IllegalStateException("Cannot replace ${target.path}: this account may not write to ${target.parent}")
            }
            throw e
        }
    }

    /** dpkg as root through pkexec: the desktop's polkit agent asks for the password. */
    private fun installDeb(deb: File) {
        val out = try {
            run(listOf("pkexec", "/usr/bin/dpkg", "-i", deb.path))
        } catch (e: java.io.IOException) {
            throw IllegalStateException("pkexec is missing; install the update with: sudo dpkg -i ${deb.path}")
        }
        when (out.code) {
            0 -> {}
            // pkexec: the password prompt was dismissed (126) or no polkit agent could ask (127).
            126 -> throw IllegalStateException("Not installed: the password prompt was closed")
            127 -> throw IllegalStateException("Not installed: no password prompt is available; run sudo dpkg -i ${deb.path}")
            else -> throw IllegalStateException("dpkg failed: ${out.lastLine}")
        }
    }

    private class Output(val code: Int, val text: String) {
        val lastLine: String get() = text.lines().lastOrNull { it.isNotBlank() }.orEmpty()
    }

    private fun run(cmd: List<String>): Output {
        val p = ProcessBuilder(cmd).redirectErrorStream(true).start()
        val text = p.inputStream.bufferedReader().readText()
        return Output(p.waitFor(), text)
    }

    /** `$APPIMAGE` when this is an AppImage, else a launcher dpkg installed as `allod`, else neither. */
    internal fun detect(appImage: String?, launcher: String?, dpkgList: File): Kind {
        appImage?.takeIf { it.isNotBlank() }?.let(::File)?.takeIf { it.isFile }?.let { return Kind.AppImage(it) }
        if (launcher != null && dpkgList.isFile && dpkgList.readLines().any { it == launcher }) {
            return Kind.Deb(File(launcher))
        }
        return Kind.Other
    }

    internal fun platform(osName: String, arch: String): String? {
        if (!osName.lowercase().startsWith("linux")) return null
        return when (arch.lowercase()) {
            "amd64", "x86_64" -> "linux-x86_64"
            "aarch64", "arm64" -> "linux-aarch64"
            else -> null
        }
    }

    /** An ELF file with the AppImage type 2 magic ("AI" 0x02 at offset 8). */
    internal fun isAppImage(head: ByteArray): Boolean =
        head.size >= 11 && head[0] == 0x7f.toByte() && head[1] == 'E'.code.toByte() && head[2] == 'L'.code.toByte() &&
            head[3] == 'F'.code.toByte() && head[8] == 'A'.code.toByte() && head[9] == 'I'.code.toByte() && head[10] == 2.toByte()

    internal fun debFields(text: String): Map<String, String> =
        text.lines().mapNotNull { l -> l.split(':', limit = 2).takeIf { it.size == 2 }?.let { it[0].trim() to it[1].trim() } }.toMap()

    /** The package version Gradle gives a release (`debPackageVersion`): `-rcN` becomes `~rcN`, which sorts first. */
    internal fun debVersion(version: String): String = version.replace("-rc", "~rc")

    /** The version without jpackage's Debian revision (`0.4.7-1` → `0.4.7`). */
    internal fun debUpstream(v: String): String = v.substringAfter(':').replace(Regex("-[0-9A-Za-z.+~]+$"), "")
}
