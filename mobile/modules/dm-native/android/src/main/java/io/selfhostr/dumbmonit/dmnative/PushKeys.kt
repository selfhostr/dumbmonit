package io.selfhostr.dumbmonit.dmnative

import android.content.Context
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.PKCS8EncodedKeySpec

/** The device's Web Push recipient keys (RFC 8291), as a browser would hold them. */
class RecipientKeys(
  val privateKey: PrivateKey,
  /** Uncompressed P-256 point, 65 bytes (`p256dh`). */
  val publicKey: ByteArray,
  /** 16 random bytes (`auth`). */
  val auth: ByteArray,
)

/**
 * One P-256 key pair and auth secret for the device, created at the first
 * `registerPush` and kept across re-registrations (the servers' stored
 * subscriptions stay decryptable). The P-256 key is a software key sealed by
 * [KeystoreVault]: ECDH inside the Keystore needs Android 12.
 */
object PushKeys {
  private const val PRIVATE = "push:private"
  private const val PUBLIC = "push:public"
  private const val AUTH = "push:auth"
  private const val TOKEN = "push:token"

  fun load(context: Context): RecipientKeys? {
    val privateBytes = SecureStore.getBytes(context, PRIVATE) ?: return null
    val publicBytes = SecureStore.getBytes(context, PUBLIC) ?: return null
    val auth = SecureStore.getBytes(context, AUTH) ?: return null
    if (publicBytes.size != 65 || auth.size != 16) return null
    val key = try {
      KeyFactory.getInstance("EC").generatePrivate(PKCS8EncodedKeySpec(privateBytes))
    } catch (_: Exception) {
      return null
    }
    return RecipientKeys(key, publicBytes, auth)
  }

  @Synchronized
  fun loadOrCreate(context: Context): RecipientKeys {
    load(context)?.let { return it }
    val generator = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }
    val pair = generator.generateKeyPair()
    val publicBytes = P256.uncompressed(pair.public as ECPublicKey)
    val auth = ByteArray(16).also { SecureRandom().nextBytes(it) }
    SecureStore.setBytes(context, PRIVATE, pair.private.encoded)
    SecureStore.setBytes(context, PUBLIC, publicBytes)
    SecureStore.setBytes(context, AUTH, auth)
    return RecipientKeys(pair.private, publicBytes, auth)
  }

  fun delete(context: Context) {
    for (key in listOf(PRIVATE, PUBLIC, AUTH, TOKEN)) SecureStore.delete(context, key)
  }

  /** Last FCM token seen by the messaging service. */
  fun saveToken(context: Context, token: String) = SecureStore.set(context, TOKEN, token)
}
