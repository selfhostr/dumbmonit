import Foundation

/// Hands notification taps and actions to JS when it listens, and keeps the
/// launch tap for `getInitialNotification`. Main queue only.
final class NotificationRouter {
  static let shared = NotificationRouter()

  weak var module: DmNativeModule?
  var openObserved = false
  var actionObserved = false
  private var initial: [String: Any]?

  func open(_ data: [String: Any]) {
    if openObserved, let module {
      module.sendEvent("onNotificationOpen", data)
    } else {
      initial = data
    }
  }

  func takeInitial() -> [String: Any]? {
    defer { initial = nil }
    return initial
  }

  /// Emits to JS when a listener exists; otherwise performs the call natively.
  /// `completion` runs once the action is handed over or done.
  func action(
    _ action: String, alertId: String, serverId: String?, targetId: String?, completion: @escaping () -> Void
  ) {
    if actionObserved, let module {
      var data: [String: Any] = ["action": action, "alertId": alertId]
      if let serverId { data["serverId"] = serverId }
      if let targetId { data["targetId"] = targetId }
      module.sendEvent("onNotificationAction", data)
      completion()
      return
    }
    AlertActionPerformer.perform(action: action, alertId: alertId, serverId: serverId, targetId: targetId) { ok in
      if !ok { AlertActionPerformer.notifyFailure() }
      completion()
    }
  }

  /// `userInfo["dm"]` as completed by the NSE.
  static func fields(
    of userInfo: [AnyHashable: Any]
  ) -> (alertId: String?, url: String?, serverId: String?, targetId: String?) {
    let dm = userInfo["dm"] as? [String: Any] ?? [:]
    return (dm["alert_id"] as? String, dm["url"] as? String, dm["server_id"] as? String, dm["target_id"] as? String)
  }
}
