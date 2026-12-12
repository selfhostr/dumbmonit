package io.selfhostr.dumbmonit.dmnative

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Seals small secrets with an AES-256-GCM key that never leaves the Android
 * Keystore (EncryptedSharedPreferences is deprecated; this is the same idea
 * without the dependency). The sealed values live in a private
 * SharedPreferences file excluded from backups by the config plugin.
 */
object KeystoreVault {
  private const val ALIAS = "dumbmonit-vault"
  private const val IV_LEN = 12

  @Synchronized
  private fun key(): SecretKey {
    val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (keyStore.getKey(ALIAS, null) as? SecretKey)?.let { return it }
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    generator.init(
      KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build(),
    )
    return generator.generateKey()
  }

  fun seal(plain: ByteArray): String {
    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    cipher.init(Cipher.ENCRYPT_MODE, key()) // the Keystore picks the IV
    return B64.encode(cipher.iv + cipher.doFinal(plain))
  }

  fun open(sealed: String): ByteArray {
    val raw = B64.decode(sealed) ?: throw IllegalArgumentException("not sealed")
    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, raw, 0, IV_LEN))
    return cipher.doFinal(raw, IV_LEN, raw.size - IV_LEN)
  }
}

/** Values of `secureSet` / `secureGet`, also read by the push service and the action receiver. */
object SecureStore {
  const val PREFS = "dm_secure"

  // Keys written by the app (multi-server layout).
  const val ACTIVE_SERVER = "servers:active"
  fun urlKey(server: String) = "server:$server:url"
  fun tokenKey(server: String) = "server:$server:token"
  fun pinKey(server: String) = "server:$server:pin"

  private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  fun set(context: Context, key: String, value: String) {
    prefs(context).edit().putString(key, KeystoreVault.seal(value.toByteArray(Charsets.UTF_8))).apply()
  }

  /** Null when absent or no longer readable (Keystore key lost after a restore). */
  fun get(context: Context, key: String): String? {
    val sealed = prefs(context).getString(key, null) ?: return null
    return try {
      KeystoreVault.open(sealed).toString(Charsets.UTF_8)
    } catch (_: Exception) {
      null
    }
  }

  fun delete(context: Context, key: String) {
    prefs(context).edit().remove(key).apply()
  }

  fun setBytes(context: Context, key: String, value: ByteArray) {
    prefs(context).edit().putString(key, KeystoreVault.seal(value)).apply()
  }

  fun getBytes(context: Context, key: String): ByteArray? {
    val sealed = prefs(context).getString(key, null) ?: return null
    return try {
      KeystoreVault.open(sealed)
    } catch (_: Exception) {
      null
    }
  }
}
