package io.selfhostr.dumbmonit.dmnative

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.widget.Toast
import java.util.concurrent.Executors

/**
 * Acknowledge / Mute 1 h pressed on a notification. Handed to JS when it
 * listens (`addNotificationActionListener`), otherwise performed here.
 */
class ActionReceiver : BroadcastReceiver() {
  companion object {
    const val ACTION = "io.selfhostr.dumbmonit.dmnative.NOTIFICATION_ACTION"
    const val EXTRA_ACTION = "dm_action"
    const val EXTRA_NOTIFICATION_ID = "dm_notification_id"
    private val executor = Executors.newSingleThreadExecutor()
  }

  override fun onReceive(context: Context, intent: Intent) {
    if (intent.action != ACTION) return
    val action = intent.getStringExtra(EXTRA_ACTION)?.takeIf { it == "ack" || it == "mute" } ?: return
    val alertId = intent.getStringExtra(Notifier.EXTRA_ALERT_ID) ?: return
    val serverId = intent.getStringExtra(Notifier.EXTRA_SERVER_ID)
    val targetId = intent.getStringExtra(Notifier.EXTRA_TARGET_ID)
    val notificationId = intent.getIntExtra(EXTRA_NOTIFICATION_ID, 0)

    if (NotificationBridge.emitAction(action, alertId, serverId, targetId)) {
      Notifier.cancel(context, notificationId)
      return
    }
    val app = context.applicationContext
    val pending = goAsync()
    executor.execute {
      try {
        val ok = AlertActions.perform(app, action, alertId, serverId, targetId)
        if (ok) {
          Notifier.cancel(app, notificationId)
        } else {
          android.os.Handler(android.os.Looper.getMainLooper()).post {
            Toast.makeText(app, R.string.dm_action_failed, Toast.LENGTH_LONG).show()
          }
        }
      } finally {
        pending.finish()
      }
    }
  }
}
