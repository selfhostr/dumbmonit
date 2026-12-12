import ExpoModulesCore
import UIKit
import UserNotifications

/// Receives the APNs token and the notification responses. Registered in
/// `expo-module.config.json` (appDelegateSubscribers). The app must not use
/// another UNUserNotificationCenter delegate (expo-notifications).
public class DmNativeAppDelegate: BaseExpoAppDelegateSubscriber, ExpoAppDelegateSubscriberProtocol, UNUserNotificationCenterDelegate {
  public func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    UNUserNotificationCenter.current().delegate = self
    NotificationCategories.register()
    return true
  }

  public func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
    PushRegistrar.shared.didRegister(deviceToken: deviceToken)
  }

  public func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
    PushRegistrar.shared.didFail(error: error)
  }

  // Shown even when the app is in the foreground.
  public func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([.banner, .list, .sound])
  }

  public func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    let fields = NotificationRouter.fields(of: response.notification.request.content.userInfo)
    let identifier = response.actionIdentifier
    DispatchQueue.main.async {
      switch identifier {
      case DmShared.ackAction, DmShared.muteAction:
        guard let alertId = fields.alertId else {
          completionHandler()
          return
        }
        let action = identifier == DmShared.ackAction ? "ack" : "mute"
        // The app may run in the background only for this: keep it alive
        // until the call returns.
        var task = UIBackgroundTaskIdentifier.invalid
        task = UIApplication.shared.beginBackgroundTask {
          UIApplication.shared.endBackgroundTask(task)
          task = .invalid
        }
        NotificationRouter.shared.action(action, alertId: alertId, serverId: fields.serverId, targetId: fields.targetId) {
          DispatchQueue.main.async {
            completionHandler()
            if task != .invalid {
              UIApplication.shared.endBackgroundTask(task)
              task = .invalid
            }
          }
        }
      case UNNotificationDismissActionIdentifier:
        completionHandler()
      default:
        var data: [String: Any] = [:]
        if let alertId = fields.alertId { data["alertId"] = alertId }
        if let url = fields.url { data["url"] = url }
        if let serverId = fields.serverId { data["serverId"] = serverId }
        NotificationRouter.shared.open(data)
        completionHandler()
      }
    }
  }
}
