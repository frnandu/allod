package net.allod.wallet

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec

/**
 * Encrypts small secrets (the saved wallets, whose links hold the connection keys) with an
 * AES-256-GCM key that lives in the Android Keystore and never leaves it. The key is made in
 * StrongBox (a separate security chip, such as the Pixel's Titan M2) where the phone has one,
 * else in the phone's secure hardware (TEE).
 *
 * The key is not bound to the screen lock on purpose: the app signs balance requests and push
 * registrations with the stored secrets, also in the background, and Android deletes
 * lock-bound keys when the screen lock is removed, which would lose every saved wallet.
 */
actual object SecureStore {
    /** v1: Keystore key without StrongBox (earlier builds). */
    private const val KEY_V1 = "allod_wallets"

    /** v2: StrongBox where available. */
    private const val KEY_V2 = "allod_wallets_v2"

    enum class Level(val label: String) {
        STRONGBOX("a separate security chip (StrongBox)"),
        TEE("the phone's secure hardware"),
        SOFTWARE("the Android Keystore (software)"),
        UNKNOWN("the Android Keystore"),
    }

    private fun keyStore() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    private fun existing(alias: String): SecretKey? = keyStore().getKey(alias, null) as? SecretKey

    private fun spec(strongBox: Boolean) =
        KeyGenParameterSpec.Builder(KEY_V2, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .apply { if (strongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) setIsStrongBoxBacked(true) }
            .build()

    private fun keyV2(): SecretKey {
        existing(KEY_V2)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            try {
                gen.init(spec(strongBox = true))
                return gen.generateKey()
            } catch (e: Exception) {
                // No StrongBox (StrongBoxUnavailableException) or it refused the key: use the TEE.
                Wallets.log("StrongBox not available (${e.javaClass.simpleName}); using secure hardware")
            }
        }
        gen.init(spec(strongBox = false))
        return gen.generateKey()
    }

    /** `v2:` + base64(iv ‖ ciphertext). */
    actual fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, keyV2())
        val out = cipher.iv + cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        return "v2:" + Base64.encodeToString(out, Base64.NO_WRAP)
    }

    actual fun decrypt(stored: String): String {
        val key = when {
            stored.startsWith("v2:") -> existing(KEY_V2)
            stored.startsWith("v1:") -> existing(KEY_V1)
            else -> throw IllegalArgumentException("unknown format")
        } ?: throw IllegalStateException("the encryption key is gone")
        val data = Base64.decode(stored.substring(3), Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, data, 0, 12))
        return String(cipher.doFinal(data, 12, data.size - 12), Charsets.UTF_8)
    }

    /** Encrypted with the old key: re-encrypt with [encrypt], then [deleteOldKey]. */
    actual fun isOld(stored: String) = stored.startsWith("v1:")

    actual fun deleteOldKey() {
        runCatching { keyStore().deleteEntry(KEY_V1) }
    }

    actual fun levelLabel(): String = level().label

    /** Where the current key lives, for Settings → Security. */
    fun level(): Level = runCatching {
        val key = existing(KEY_V2) ?: return Level.UNKNOWN
        val info = SecretKeyFactory.getInstance(key.algorithm, "AndroidKeyStore").getKeySpec(key, KeyInfo::class.java) as KeyInfo
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            when (info.securityLevel) {
                KeyProperties.SECURITY_LEVEL_STRONGBOX -> Level.STRONGBOX
                KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> Level.TEE
                KeyProperties.SECURITY_LEVEL_SOFTWARE -> Level.SOFTWARE
                else -> Level.UNKNOWN
            }
        } else {
            @Suppress("DEPRECATION")
            if (info.isInsideSecureHardware) Level.TEE else Level.SOFTWARE
        }
    }.getOrDefault(Level.UNKNOWN)
}
