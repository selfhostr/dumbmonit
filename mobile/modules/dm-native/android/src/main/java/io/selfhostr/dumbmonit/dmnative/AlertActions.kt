package io.selfhostr.dumbmonit.dmnative

import android.content.Context
import java.net.URLEncoder
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import org.json.JSONObject

/**
 * Performs Acknowledge / Mute 1 h without JS, with the server's stored Bearer
 * token and pin:
 * - Acknowledge: `POST {server}/api/alerts/{fingerprint}/ack` (server default duration);
 * - Mute 1 h: `POST {server}/api/alerts/silences`, a one-off maintenance window
 *   on the alert's monitor (`target_id`) for one hour; without a monitor id,
 *   an acknowledgement of the alert for one hour.
 */
object AlertActions {
  const val MUTE_SECONDS = 3600

  /** Blocking: call off the main thread. */
  fun perform(context: Context, action: String, alertId: String, serverId: String?, targetId: String? = null): Boolean {
    val server = serverId ?: SecureStore.get(context, SecureStore.ACTIVE_SERVER) ?: return false
    val base = SecureStore.get(context, SecureStore.urlKey(server)) ?: return false
    val token = SecureStore.get(context, SecureStore.tokenKey(server)) ?: return false
    var url = ackUrl(base, alertId) ?: return false
    var body = "{}"
    if (action == "mute") {
      val target = targetId?.toLongOrNull()
      val silences = silencesUrl(base)
      if (target != null && silences != null) {
        url = silences
        body = muteBody(target, System.currentTimeMillis())
      } else {
        body = "{\"duration_secs\":$MUTE_SECONDS}"
      }
    }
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

  /** `{base}/api/alerts/silences`. */
  fun silencesUrl(base: String): String? {
    val root = base.trim().trimEnd('/')
    return if (root.isEmpty()) null else "$root/api/alerts/silences"
  }

  /** Body of `POST /api/alerts/silences`: a one-hour window on the monitor, from now. */
  fun muteBody(targetId: Long, nowMillis: Long): String {
    val format = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US)
    format.timeZone = TimeZone.getTimeZone("UTC")
    val schedule = JSONObject()
      .put("kind", "once")
      .put("starts_at", format.format(Date(nowMillis)))
      .put("ends_at", format.format(Date(nowMillis + MUTE_SECONDS * 1000L)))
    return JSONObject()
      .put("name", "Muted from the mobile app")
      .put("target_id", targetId)
      .put("schedule", schedule)
      .toString()
  }
}
