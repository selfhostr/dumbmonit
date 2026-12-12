package io.selfhostr.dumbmonit.dmnative

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat

/** Shows the alert notifications, with Acknowledge / Mute 1 h on firing alerts. */
object Notifier {
  const val CHANNEL = "dm_alerts"
  const val EXTRA_ALERT_ID = "dm_alert_id"
  const val EXTRA_URL = "dm_url"
  const val EXTRA_SERVER_ID = "dm_server_id"
  const val EXTRA_TARGET_ID = "dm_target_id"
  const val EXTRA_FROM_NOTIFICATION = "dm_from_notification"

  const val GENERIC_TITLE = "DumbMonit"
  const val GENERIC_BODY = "New alert"

  fun ensureChannel(context: Context) {
    val channel = NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_HIGH)
      .setName(context.getString(R.string.dm_channel_alerts))
      .build()
    NotificationManagerCompat.from(context).createNotificationChannel(channel)
  }

  /** Same id for one alert: the resolution replaces the firing notification. */
  fun idFor(payload: PushPayload?): Int =
    (payload?.tag ?: payload?.alertId)?.hashCode() ?: (System.currentTimeMillis() and 0x7fffffffL).toInt()

  fun show(context: Context, payload: PushPayload?) {
    ensureChannel(context)
    val manager = NotificationManagerCompat.from(context)
    if (!manager.areNotificationsEnabled()) return
    val id = idFor(payload)

    val builder = NotificationCompat.Builder(context, CHANNEL)
      .setSmallIcon(R.drawable.dm_ic_notification)
      .setContentTitle(payload?.title ?: GENERIC_TITLE)
      .setContentText(payload?.body ?: GENERIC_BODY)
      .setStyle(NotificationCompat.BigTextStyle().bigText(payload?.body ?: GENERIC_BODY))
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setCategory(NotificationCompat.CATEGORY_STATUS)
      .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
      .setAutoCancel(true)
      .setContentIntent(openIntent(context, id, payload))

    val alertId = payload?.alertId
    if (payload != null && alertId != null && !payload.resolved) {
      builder.addAction(0, context.getString(R.string.dm_action_ack), actionIntent(context, id, "ack", alertId, payload))
      builder.addAction(0, context.getString(R.string.dm_action_mute), actionIntent(context, id, "mute", alertId, payload))
    }
    try {
      manager.notify(id, builder.build())
    } catch (_: SecurityException) {
      // POST_NOTIFICATIONS revoked between the check and the call.
    }
  }

  fun cancel(context: Context, id: Int) = NotificationManagerCompat.from(context).cancel(id)

  private fun openIntent(context: Context, id: Int, payload: PushPayload?): PendingIntent? {
    val launch = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
    launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
    launch.putExtra(EXTRA_FROM_NOTIFICATION, true)
    payload?.alertId?.let { launch.putExtra(EXTRA_ALERT_ID, it) }
    payload?.url?.let { launch.putExtra(EXTRA_URL, it) }
    payload?.serverId?.let { launch.putExtra(EXTRA_SERVER_ID, it) }
    return PendingIntent.getActivity(
      context,
      id,
      launch,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )
  }

  private fun actionIntent(context: Context, id: Int, action: String, alertId: String, payload: PushPayload): PendingIntent {
    val intent = Intent(context, ActionReceiver::class.java)
      .setAction(ActionReceiver.ACTION)
      .putExtra(ActionReceiver.EXTRA_ACTION, action)
      .putExtra(EXTRA_ALERT_ID, alertId)
      .putExtra(ActionReceiver.EXTRA_NOTIFICATION_ID, id)
    payload.serverId?.let { intent.putExtra(EXTRA_SERVER_ID, it) }
    payload.targetId?.let { intent.putExtra(EXTRA_TARGET_ID, it) }
    // Distinct request codes: one PendingIntent per (notification, action).
    val requestCode = id * 31 + if (action == "ack") 1 else 2
    return PendingIntent.getBroadcast(
      context,
      requestCode,
      intent,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )
  }

  /** The tap data carried by a launch intent, or null. */
  fun openData(intent: Intent?): Map<String, Any>? {
    if (intent == null || !intent.getBooleanExtra(EXTRA_FROM_NOTIFICATION, false)) return null
    val data = HashMap<String, Any>()
    intent.getStringExtra(EXTRA_ALERT_ID)?.let { data["alertId"] = it }
    intent.getStringExtra(EXTRA_URL)?.let { data["url"] = it }
    intent.getStringExtra(EXTRA_SERVER_ID)?.let { data["serverId"] = it }
    return data
  }

  /** Read once: a later resume of the same activity must not replay it. */
  fun consume(intent: Intent?) {
    intent?.removeExtra(EXTRA_FROM_NOTIFICATION)
  }
}
