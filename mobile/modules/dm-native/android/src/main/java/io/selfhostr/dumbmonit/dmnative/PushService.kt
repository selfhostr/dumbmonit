package io.selfhostr.dumbmonit.dmnative

import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage

/**
 * Receives the relay's FCM data messages. The encrypted body (base64 of the
 * exact RFC 8291 `aes128gcm` body the server posted) is read from `enc`,
 * `dm.enc` or the legacy `b` key. On any failure a generic "New alert" is
 * shown: nothing readable travels through FCM.
 */
class PushService : FirebaseMessagingService() {
  override fun onMessageReceived(message: RemoteMessage) {
    val data = message.data
    val encoded = data["enc"] ?: data["dm.enc"] ?: data["b"] ?: return
    val payload = decrypt(encoded)
    Notifier.show(this, payload)
  }

  private fun decrypt(encoded: String): PushPayload? {
    val body = B64.decode(encoded) ?: return null
    val keys = PushKeys.load(this) ?: return null
    return try {
      val plain = WebPushDecryptor.decrypt(body, keys.privateKey, keys.publicKey, keys.auth)
      PushPayload.parse(plain.toString(Charsets.UTF_8))
    } catch (_: Exception) {
      null
    }
  }

  override fun onNewToken(token: String) {
    // The app calls registerPush at start and re-subscribes with the new token.
    PushKeys.saveToken(this, token)
  }
}
