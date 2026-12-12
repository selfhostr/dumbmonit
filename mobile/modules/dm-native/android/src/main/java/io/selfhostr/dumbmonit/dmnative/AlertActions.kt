package io.selfhostr.dumbmonit.dmnative

import android.content.Context
import java.net.URLEncoder

/**
 * Performs Acknowledge / Mute 1 h without JS: `POST {server}/api/alerts/{fingerprint}/ack`
 * with the server's stored Bearer token and pin (mute = ack for 3600 s, like
 * the server's own "Snooze 1 h" notification link).
 */
object AlertActions {
  const val MUTE_SECONDS = 3600

  /** Blocking: call off the main thread. */
  fun perform(context: Context, action: String, alertId: String, serverId: String?): Boolean {
    val server = serverId ?: SecureStore.get(context, SecureStore.ACTIVE_SERVER) ?: return false
    val base = SecureStore.get(context, SecureStore.urlKey(server)) ?: return false
    val token = SecureStore.get(context, SecureStore.tokenKey(server)) ?: return false
    val url = ackUrl(base, alertId) ?: return false
    val body = if (action == "mute") "{\"duration_secs\":$MUTE_SECONDS}" else "{}"
    return try {
      val result = PinnedHttp.execute(
        PinnedRequest(
          url = url,
          method = "POST",
          headers = mapOf(
            "Authorization" to "Bearer $token",
            "Content-Type" to "application/json",
            "Accept" to "application/json",
            "X-Requested-With" to "DumbMonit",
          ),
          body = body,
          timeoutMs = 20_000,
          pin = SecureStore.get(context, SecureStore.pinKey(server)),
        ),
      )
      result.status in 200..299
    } catch (_: PinnedFailure) {
      false
    }
  }

  /** `{base}/api/alerts/{fingerprint}/ack`, the fingerprint as one path segment. */
  fun ackUrl(base: String, alertId: String): String? {
    val root = base.trim().trimEnd('/')
    if (root.isEmpty() || alertId.isEmpty()) return null
    val segment = URLEncoder.encode(alertId, "UTF-8").replace("+", "%20")
    return "$root/api/alerts/$segment/ack"
  }
}
