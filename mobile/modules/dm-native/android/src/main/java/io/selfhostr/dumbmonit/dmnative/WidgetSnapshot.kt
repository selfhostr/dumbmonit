package io.selfhostr.dumbmonit.dmnative

import org.json.JSONObject

/** Data shown by the home screen widget, written by the app through `updateWidgetSnapshot`. */
data class WidgetSnapshot(
  /** ok | warning | critical | unknown */
  val status: String,
  val statusLabel: String?,
  val openAlerts: Int,
  val alerts: List<Alert>,
  /** Unix milliseconds. */
  val updatedAt: Long?,
  val serverName: String?,
  val openAlertsLabel: String?,
  val noAlertsLabel: String?,
  val updatedLabel: String?,
) {
  data class Alert(val id: String, val title: String, val severity: String?, val target: String?)

  companion object {
    /** Null when the JSON is not a snapshot (same rules as on iOS). */
    fun parse(json: String): WidgetSnapshot? = try {
      val obj = JSONObject(json)
      val alerts = obj.getJSONArray("alerts")
      val list = ArrayList<Alert>()
      for (i in 0 until alerts.length()) {
        val alert = alerts.getJSONObject(i)
        list.add(Alert(alert.getString("id"), alert.getString("title"), opt(alert, "severity"), opt(alert, "target")))
      }
      val labels = obj.optJSONObject("labels")
      WidgetSnapshot(
        status = obj.getString("status"),
        statusLabel = opt(obj, "statusLabel"),
        openAlerts = obj.getInt("openAlerts"),
        alerts = list,
        updatedAt = if (obj.has("updatedAt") && !obj.isNull("updatedAt")) obj.getDouble("updatedAt").toLong() else null,
        serverName = opt(obj, "serverName"),
        openAlertsLabel = labels?.let { opt(it, "openAlerts") },
        noAlertsLabel = labels?.let { opt(it, "noAlerts") },
        updatedLabel = labels?.let { opt(it, "updated") },
      )
    } catch (_: Exception) {
      null
    }

    private fun opt(obj: JSONObject, key: String): String? =
      if (obj.has(key) && !obj.isNull(key)) obj.optString(key).ifEmpty { null } else null
  }
}
