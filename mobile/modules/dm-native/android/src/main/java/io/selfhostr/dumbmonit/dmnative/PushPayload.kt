package io.selfhostr.dumbmonit.dmnative

import org.json.JSONObject

/**
 * The decrypted Web Push payload written by the server
 * (`crates/server/src/notify/webpush`, `payload_for`): `title`, `body`,
 * `url` (relative), `tag` (alert fingerprint), `severity`, `resolved`,
 * `timestamp`, optional `actions`; `alert_id`, `target_id` and `server_id`
 * when present.
 */
data class PushPayload(
  val title: String,
  val body: String,
  val url: String?,
  /** Alert fingerprint: `alert_id` when sent, else `tag`. */
  val alertId: String?,
  val serverId: String?,
  val resolved: Boolean,
  /** Groups the notifications of one alert (resolution replaces firing). */
  val tag: String?,
  /** Monitor id (`target_id`), for Mute 1 h (a maintenance window on it). */
  val targetId: String? = null,
) {
  companion object {
    fun parse(json: String): PushPayload? {
      val obj = try {
        JSONObject(json)
      } catch (_: Exception) {
        return null
      }
      val title = obj.optString("title", "").trim()
      if (title.isEmpty()) return null
      val tag = text(obj, "tag")
      return PushPayload(
        title = title,
        body = obj.optString("body", ""),
        url = text(obj, "url"),
        alertId = text(obj, "alert_id") ?: tag,
        serverId = text(obj, "server_id"),
        resolved = obj.optBoolean("resolved", false),
        tag = tag,
        targetId = text(obj, "target_id"),
      )
    }

    /** Non-empty string, or a number written as text. */
    private fun text(obj: JSONObject, key: String): String? {
      if (!obj.has(key) || obj.isNull(key)) return null
      return when (val value = obj.get(key)) {
        is String -> value.trim().ifEmpty { null }
        is Number -> value.toString()
        else -> null
      }
    }
  }
}
