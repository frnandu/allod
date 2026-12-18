import org.jetbrains.compose.desktop.application.dsl.TargetFormat
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("org.jetbrains.kotlin.multiplatform")
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.compose")
}

/**
 * The version is android/version.properties (`version=X.Y.Z`), and nowhere else: release and
 * debug builds use it, scripts/publish-app.sh refuses a release whose tag has another one, and
 * Zapstore checks the APK's version against it. Change it with `just android-version X.Y.Z`.
 *
 * The version code must grow with every release (NIP-82 and Android both rely on it):
 * X.Y.Z -> ((X*100 + Y)*100 + Z)*100 + 99, and a release candidate X.Y.Z-rcN gets N (1..98)
 * instead of 99, so it sorts before its release. scripts/android-release-check.sh computes the
 * same number; keep the two in step.
 */
val appVersion: String = rootProject.file("version.properties").readLines()
    .firstNotNullOfOrNull { Regex("""^version\s*=\s*(\S+)\s*$""").find(it)?.groupValues?.get(1) }
    ?: error("android/version.properties has no version=X.Y.Z line")

fun allodVersionCode(v: String): Int {
    val m = Regex("""^(\d+)\.(\d+)\.(\d+)(?:-rc\.?(\d+))?$""").matchEntire(v)
        ?: error("android/version.properties: version must be X.Y.Z or X.Y.Z-rcN, not $v")
    val (x, y, z) = m.groupValues.subList(1, 4).map { it.toInt() }
    val rc = m.groupValues[4].takeIf { it.isNotEmpty() }?.toInt()
    require(y < 100 && z < 100) { "minor and patch must be below 100: $v" }
    require(rc == null || rc in 1..98) { "release candidate number must be 1..98: $v" }
    require(x < 2000) { "major version too large for an Android version code: $v" }
    return ((x * 100 + y) * 100 + z) * 100 + (rc ?: 99)
}

/** Release signing key, from the environment only (never in the repository). */
val releaseKeystore: String? = System.getenv("ALLOD_ANDROID_KEYSTORE")?.takeIf { it.isNotBlank() }

/** rust-nostr's JVM jar, as published (native libraries for every OS). */
val nostrJvm: Configuration by configurations.creating { isTransitive = false }
dependencies { nostrJvm("org.rust-nostr:nostr-sdk-jvm:0.44.2") }

/** JNA's name for the platform this build runs on, as used for the folders in the jar. */
val jnaPlatform: String = run {
    val os = System.getProperty("os.name").lowercase()
    val arch = when (val a = System.getProperty("os.arch").lowercase()) {
        "amd64", "x86_64" -> "x86-64"
        "arm64" -> "aarch64"
        else -> a
    }
    when {
        os.startsWith("linux") -> "linux-$arch"
        os.startsWith("mac") -> "darwin-$arch"
        os.startsWith("windows") -> "win32-$arch"
        else -> error("unsupported desktop OS: $os")
    }
}

/**
 * The rust-nostr jar with only this platform's native library: desktop packages are built on
 * the OS (and CPU) they are for, as jpackage requires anyway.
 */
val nostrJvmForHost = tasks.register<Jar>("nostrJvmForHost") {
    archiveFileName.set("nostr-sdk-jvm-$jnaPlatform.jar")
    destinationDirectory.set(layout.buildDirectory.dir("nostr-jvm"))
    from(nostrJvm.elements.map { files -> files.map { zipTree(it) } }) {
        include("rust/**", "META-INF/*.kotlin_module", "$jnaPlatform/**")
    }
}

/**
 * Kotlin Multiplatform: one code base for Android and desktop (Linux first; the JVM target also
 * runs on macOS and Windows). Source sets:
 *
 * - `commonMain`: Compose resources (fonts) only, so far.
 * - `jvmSharedMain`: almost all of the app (NWC, payments, the Compose UI), shared by both
 *   targets; it may use JDK APIs and JVM libraries, since every target is a JVM.
 * - `androidMain` / `desktopMain`: the platform edges (secret storage, unlock, push, QR camera,
 *   updates, links), behind the small `Platform*` interfaces in `jvmSharedMain`.
 */
kotlin {
    androidTarget {
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
    }
    jvm("desktop") {
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
    }

    sourceSets {
        val jvmSharedMain by creating { dependsOn(commonMain.get()) }
        val jvmSharedTest by creating { dependsOn(commonTest.get()) }
        androidMain.get().dependsOn(jvmSharedMain)
        val desktopMain by getting { dependsOn(jvmSharedMain) }
        val androidUnitTest by getting { dependsOn(jvmSharedTest) }
        val desktopTest by getting { dependsOn(jvmSharedTest) }

        commonMain.dependencies {
            implementation(compose.runtime)
            implementation(compose.foundation)
            implementation(compose.material3)
            implementation(compose.ui)
            implementation(compose.components.resources)
            implementation("org.jetbrains.compose.material:material-icons-core:1.7.3")
            implementation("org.jetbrains.androidx.lifecycle:lifecycle-runtime-compose:2.9.6")
            implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.10.2")
        }
        jvmSharedMain.dependencies {
            // BIP-353: DNS lookups validated with DNSSEC from the root keys.
            implementation("dnsjava:dnsjava:3.7.1")
            // QR generation, and reading a picture on the desktop (Android scans with zxing-cpp).
            implementation("com.google.zxing:core:3.5.3")
        }
        androidMain.dependencies {
            // Nostr: keys, NIP-44, events and relays (rust-nostr bindings).
            implementation("org.rust-nostr:nostr-sdk:0.44.2") {
                exclude(group = "net.java.dev.jna", module = "jna")
            }
            // JNA with its Android native libraries.
            implementation("net.java.dev.jna:jna:5.17.0@aar")
            // UnifiedPush: endpoint from the distributor (e.g. ntfy), Web Push decryption.
            implementation("org.unifiedpush.android:connector:3.3.5")
            // QR scanning: CameraX for the camera, zxing-cpp (native, no Google services) to read
            // the codes. CameraX 1.6 and zxing-cpp 3.2 need a newer compileSdk and AGP.
            implementation("androidx.camera:camera-camera2:1.5.3")
            implementation("androidx.camera:camera-view:1.5.3")
            implementation("io.github.zxing-cpp:android:3.0.2")
            // Fingerprint / screen lock before payments (Settings → Security).
            implementation("androidx.biometric:biometric:1.1.0")
            implementation("androidx.core:core-ktx:1.15.0")
            implementation("androidx.activity:activity-compose:1.9.3")
            implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
        }
        desktopMain.dependencies {
            implementation(compose.desktop.currentOs)
            // The same rust-nostr bindings, with only this platform's native library (the
            // published jar carries all of them: about 90 MB). See nostrJvmForHost below.
            implementation(files(nostrJvmForHost))
            implementation("net.java.dev.jna:jna:5.17.0")
            implementation("org.slf4j:slf4j-api:1.7.36")
            // Android ships org.json; the desktop needs it as a library.
            implementation("org.json:json:20240303")
            implementation("org.jetbrains.kotlinx:kotlinx-coroutines-swing:1.10.2")
        }
        jvmSharedTest.dependencies {
            implementation(kotlin("test-junit"))
            implementation("junit:junit:4.13.2")
            implementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
        }
        androidUnitTest.dependencies {
            implementation("org.json:json:20240303")
        }
    }
}

android {
    // Same as applicationId: the generated R and BuildConfig are me.allod.*, while the Kotlin
    // sources stay in net.allod.wallet. Zapstore compares the ids declared here with the APK's
    // package, so this file must name no other id.
    namespace = "me.allod"
    compileSdk = 35

    defaultConfig {
        // The package name; also the NIP-82 app identifier Zapstore lists it under.
        applicationId = "me.allod"
        minSdk = 26
        manifestPlaceholders["appLabel"] = "allod"
        targetSdk = 35
        versionCode = allodVersionCode(appVersion)
        versionName = appVersion
    }

    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("ALLOD_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ALLOD_ANDROID_KEY_ALIAS") ?: "allod"
                keyPassword = System.getenv("ALLOD_ANDROID_KEY_PASSWORD") ?: System.getenv("ALLOD_ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        debug {
            // Its own package, so it installs next to a release build (see AndroidManifest's appLabel).
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
            manifestPlaceholders["appLabel"] = "allod debug"
        }
        release {
            isMinifyEnabled = false
            // Unsigned without ALLOD_ANDROID_KEYSTORE; publish-app.sh refuses that.
            signingConfig = if (releaseKeystore != null) signingConfigs.getByName("release") else null
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint {
        // lifecycle 2.9's LiveData check is built for a newer lint than AGP 8.7's and crashes
        // the release build's lintVital ("Found class KaCallableMemberCall, but interface was
        // expected"). The app has no LiveData. Drop this once AGP is upgraded.
        disable += "NullSafeMutableLiveData"
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }
}

/** The desktop build's version, as Android's BuildConfig has it. */
val desktopBuildInfo = tasks.register("desktopBuildInfo") {
    val out = layout.buildDirectory.dir("generated/desktopBuildInfo")
    val name = appVersion
    val code = allodVersionCode(appVersion)
    inputs.property("version", name)
    outputs.dir(out)
    doLast {
        val f = out.get().file("net/allod/wallet/desktop/BuildInfo.kt").asFile
        f.parentFile.mkdirs()
        f.writeText(
            """
            |package net.allod.wallet.desktop
            |
            |object BuildInfo {
            |    const val VERSION_NAME = "$name"
            |    const val VERSION_CODE = ${code}L
            |}
            |""".trimMargin(),
        )
    }
}
kotlin.sourceSets.getByName("desktopMain").kotlin.srcDir(desktopBuildInfo)

compose.resources {
    packageOfResClass = "net.allod.wallet.resources"
    generateResClass = always
}

compose.desktop {
    application {
        mainClass = "net.allod.wallet.desktop.MainKt"
        nativeDistributions {
            // Linux first: .deb (packageDeb), .rpm (packageRpm, needs rpmbuild) and AppImage.
            targetFormats(TargetFormat.Deb, TargetFormat.Rpm, TargetFormat.AppImage)
            // The name people see (menu, window); the Linux package itself is "allod".
            packageName = "Allod"
            // jpackage wants X.Y.Z (no -rc suffix).
            packageVersion = appVersion.substringBefore('-')
            description = "Allod: a Nostr Wallet Connect wallet"
            vendor = "Allod"
            licenseFile.set(rootProject.file("../LICENSE"))
            // From ./gradlew suggestRuntimeModules, plus EC crypto (TLS, DNSSEC) and locale data (dates).
            modules("java.instrument", "java.naming", "java.net.http", "jdk.unsupported", "jdk.crypto.ec", "jdk.localedata")
            linux {
                packageName = "allod"
                // dpkg sorts X.Y.Z~rcN before X.Y.Z; jpackage alone would give both X.Y.Z.
                debPackageVersion = appVersion.replace("-rc", "~rc")
                iconFile.set(project.file("desktop/allod.png"))
                debMaintainer = "allod@allod.me"
                menuGroup = "Office;Finance"
                appCategory = "Office"
            }
        }
    }
}
