package io.selfhostr.dumbmonit.dmnative

/** Links the receivers to the JS module while it is alive and listening. */
object NotificationBridge {
  @Volatile var module: DmNativeModule? = null
  @Volatile var openObserved = false
  @Volatile var actionObserved = false

  /** True when JS received the action and will perform it. */
  fun emitAction(action: String, alertId: String, serverId: String?, targetId: String? = null): Boolean {
    val target = module ?: return false
    if (!actionObserved) return false
    val data = HashMap<String, Any?>()
    data["action"] = action
    data["alertId"] = alertId
    if (serverId != null) data["serverId"] = serverId
    if (targetId != null) data["targetId"] = targetId
    return try {
      target.sendEvent("onNotificationAction", data)
      true
    } catch (_: Exception) {
      false
    }
  }
}
