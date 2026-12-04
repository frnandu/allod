plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

/**
 * Release builds take their version from the Allod release (`-Pallod.version=0.4.2`, set by
 * scripts/publish-nostr.sh); local builds use the version below.
 *
 * The version code must grow with every release (NIP-82 and Android both rely on it):
 * X.Y.Z -> ((X*100 + Y)*100 + Z)*100 + 99, and a release candidate X.Y.Z-rcN gets N (1..98)
 * instead of 99, so it sorts before its release. scripts/android-release-check.sh computes the
 * same number; keep the two in step.
 */
val allodVersion: String? = (findProperty("allod.version") as String?)?.removePrefix("v")

fun allodVersionCode(v: String): Int {
    val m = Regex("""^(\d+)\.(\d+)\.(\d+)(?:-rc\.?(\d+))?$""").matchEntire(v)
        ?: error("allod.version must be X.Y.Z or X.Y.Z-rcN, not $v")
    val (x, y, z) = m.groupValues.subList(1, 4).map { it.toInt() }
    val rc = m.groupValues[4].takeIf { it.isNotEmpty() }?.toInt()
    require(y < 100 && z < 100) { "minor and patch must be below 100: $v" }
    require(rc == null || rc in 1..98) { "release candidate number must be 1..98: $v" }
    require(x < 2000) { "major version too large for an Android version code: $v" }
    return ((x * 100 + y) * 100 + z) * 100 + (rc ?: 99)
}

/** Release signing key, from the environment only (never in the repository). */
val releaseKeystore: String? = System.getenv("ALLOD_ANDROID_KEYSTORE")?.takeIf { it.isNotBlank() }

android {
    namespace = "net.allod.wallet"
    compileSdk = 35

    defaultConfig {
        // The package name; also the NIP-82 app identifier Zapstore lists it under.
        applicationId = "me.allod"
        minSdk = 26
        targetSdk = 35
        // Same as the Allod server release; -Pallod.version overrides it when publishing.
        val version = allodVersion ?: "0.4.1"
        versionCode = allodVersionCode(version)
        versionName = version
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
        release {
            isMinifyEnabled = false
            // Unsigned without ALLOD_ANDROID_KEYSTORE; publish-nostr.sh refuses that.
            signingConfig = if (releaseKeystore != null) signingConfigs.getByName("release") else null
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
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

dependencies {
    // Nostr: keys, NIP-44, events and relays (rust-nostr bindings).
    implementation("org.rust-nostr:nostr-sdk:0.44.2") {
        exclude(group = "net.java.dev.jna", module = "jna")
    }
    // JNA with its Android native libraries.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    // UnifiedPush: endpoint from the distributor (e.g. ntfy), Web Push decryption.
    implementation("org.unifiedpush.android:connector:3.3.5")
    // BIP-353: DNS lookups validated with DNSSEC from the root keys.
    implementation("dnsjava:dnsjava:3.7.1")
    // QR scanning and generation.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")

    // Fingerprint / screen lock before payments (Settings → Security).
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}
