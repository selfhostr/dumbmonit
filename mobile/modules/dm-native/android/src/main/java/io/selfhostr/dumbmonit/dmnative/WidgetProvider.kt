package io.selfhostr.dumbmonit.dmnative

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.text.format.DateUtils
import android.view.View
import android.widget.RemoteViews

/**
 * Home screen widget: global status, open alert count, top 3 alerts. The app
 * writes the data (`updateWidgetSnapshot`); the widget never talks to the network.
 */
class WidgetProvider : AppWidgetProvider() {
  companion object {
    private const val PREFS = "dm_widget"
    private const val KEY = "snapshot"

    /** Validates, stores and redraws; false when the JSON is not a snapshot. */
    fun save(context: Context, json: String): Boolean {
      if (WidgetSnapshot.parse(json) == null) return false
      context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, json).apply()
      refreshAll(context)
      return true
    }

    fun load(context: Context): WidgetSnapshot? =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)?.let { WidgetSnapshot.parse(it) }

    fun refreshAll(context: Context) {
      val manager = AppWidgetManager.getInstance(context)
      val ids = manager.getAppWidgetIds(ComponentName(context, WidgetProvider::class.java))
      for (id in ids) manager.updateAppWidget(id, render(context, load(context)))
    }

    private val alertRows = intArrayOf(R.id.dm_widget_alert1, R.id.dm_widget_alert2, R.id.dm_widget_alert3)

    private fun statusColor(context: Context, status: String?): Int = context.getColor(
      when (status) {
        "ok" -> R.color.dm_widget_ok
        "warning", "info" -> R.color.dm_widget_warning
        "critical" -> R.color.dm_widget_critical
        else -> R.color.dm_widget_muted
      },
    )

    /** Status is never colour-only: a symbol goes with the label. */
    private fun statusSymbol(status: String?): String = when (status) {
      "ok" -> "✓"
      "warning", "info" -> "!"
      "critical" -> "✕"
      else -> "?"
    }

    private fun render(context: Context, snapshot: WidgetSnapshot?): RemoteViews {
      val views = RemoteViews(context.packageName, R.layout.dm_widget)
      views.setOnClickPendingIntent(R.id.dm_widget_root, openIntent(context, null))
      if (snapshot == null) {
        views.setTextViewText(R.id.dm_widget_status, context.getString(R.string.dm_widget_empty))
        views.setTextColor(R.id.dm_widget_status, statusColor(context, null))
        views.setTextViewText(R.id.dm_widget_count, "")
        views.setViewVisibility(R.id.dm_widget_count_label, View.GONE)
        views.setViewVisibility(R.id.dm_widget_updated, View.GONE)
        for (row in alertRows) views.setViewVisibility(row, View.GONE)
        return views
      }
      val label = snapshot.statusLabel ?: context.getString(
        when (snapshot.status) {
          "ok" -> R.string.dm_widget_ok
          "warning" -> R.string.dm_widget_warning
          "critical" -> R.string.dm_widget_critical
          else -> R.string.dm_widget_unknown
        },
      )
      views.setTextViewText(R.id.dm_widget_status, "${statusSymbol(snapshot.status)}  $label")
      views.setTextColor(R.id.dm_widget_status, statusColor(context, snapshot.status))
      views.setTextViewText(R.id.dm_widget_count, snapshot.openAlerts.toString())
      views.setViewVisibility(R.id.dm_widget_count_label, View.VISIBLE)
      views.setTextViewText(
        R.id.dm_widget_count_label,
        snapshot.openAlertsLabel ?: context.getString(R.string.dm_widget_open_alerts),
      )
      val updatedAt = snapshot.updatedAt
      if (updatedAt != null) {
        val relative = DateUtils.getRelativeTimeSpanString(updatedAt, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
        views.setTextViewText(
          R.id.dm_widget_updated,
          "${snapshot.updatedLabel ?: context.getString(R.string.dm_widget_updated)} $relative",
        )
        views.setViewVisibility(R.id.dm_widget_updated, View.VISIBLE)
      } else {
        views.setViewVisibility(R.id.dm_widget_updated, View.GONE)
      }
      val top = snapshot.alerts.take(3)
      alertRows.forEachIndexed { index, row ->
        val alert = top.getOrNull(index)
        if (alert == null) {
          if (index == 0 && top.isEmpty()) {
            views.setViewVisibility(row, View.VISIBLE)
            views.setTextViewText(row, snapshot.noAlertsLabel ?: context.getString(R.string.dm_widget_no_alerts))
            views.setTextColor(row, statusColor(context, null))
          } else {
            views.setViewVisibility(row, View.GONE)
          }
        } else {
          val target = alert.target?.let { " · $it" } ?: ""
          val severity = if (alert.severity == "critical") "critical" else "warning"
          views.setViewVisibility(row, View.VISIBLE)
          views.setTextViewText(row, "${statusSymbol(severity)}  ${alert.title}$target")
          views.setTextColor(row, statusColor(context, severity))
          views.setOnClickPendingIntent(row, openIntent(context, alert.id))
        }
      }
      return views
    }

    /** `dumbmonit://alerts` or `dumbmonit://alerts/<id>`, inside this app only. */
    private fun openIntent(context: Context, alertId: String?): PendingIntent {
      val uri = if (alertId == null) Uri.parse("dumbmonit://alerts") else Uri.parse("dumbmonit://alerts/" + Uri.encode(alertId))
      val intent = Intent(Intent.ACTION_VIEW, uri)
        .setPackage(context.packageName)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
      return PendingIntent.getActivity(
        context,
        alertId?.hashCode() ?: 0,
        intent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
    }
  }

  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    val snapshot = load(context)
    for (id in ids) manager.updateAppWidget(id, render(context, snapshot))
  }
}
