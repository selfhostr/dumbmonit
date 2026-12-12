import UIKit
import UserNotifications

struct PushFailure: Error {
  /// PERMISSION_DENIED | REGISTRATION_FAILED
  let code: String
  let message: String
}

/// Asks for the notification permission and waits for the APNs token that
/// `DmNativeAppDelegate` receives. All state lives on the main queue.
final class PushRegistrar {
  static let shared = PushRegistrar()

  private var waiters: [UUID: (Result<String, PushFailure>) -> Void] = [:]
  private var lastToken: String?

  func register(completion: @escaping (Result<String, PushFailure>) -> Void) {
    let center = UNUserNotificationCenter.current()
    center.requestAuthorization(options: [.alert, .sound, .badge]) { granted, error in
      DispatchQueue.main.async {
        guard granted else {
          completion(.failure(PushFailure(code: "PERMISSION_DENIED", message: error?.localizedDescription ?? "Notifications are not allowed")))
          return
        }
        NotificationCategories.register()
        let id = UUID()
        self.waiters[id] = completion
        UIApplication.shared.registerForRemoteNotifications()
        DispatchQueue.main.asyncAfter(deadline: .now() + 30) {
          self.waiters.removeValue(forKey: id)?(.failure(PushFailure(code: "REGISTRATION_FAILED", message: "No APNs token after 30 s")))
        }
      }
    }
  }

  func unregister() {
    DispatchQueue.main.async {
      UIApplication.shared.unregisterForRemoteNotifications()
      self.lastToken = nil
    }
  }

  func didRegister(deviceToken: Data) {
    let token = deviceToken.map { String(format: "%02x", $0) }.joined()
    DispatchQueue.main.async {
      self.lastToken = token
      self.flush(.success(token))
    }
  }

  func didFail(error: Error) {
    DispatchQueue.main.async {
      self.flush(.failure(PushFailure(code: "REGISTRATION_FAILED", message: error.localizedDescription)))
    }
  }

  private func flush(_ result: Result<String, PushFailure>) {
    let pending = Array(waiters.values)
    waiters.removeAll()
    pending.forEach { $0(result) }
  }
}

enum NotificationCategories {
  /// Acknowledge / Mute 1 h, run in the background (no app launch to the
  /// foreground), only on an unlocked device.
  static func register() {
    let ack = UNNotificationAction(identifier: DmShared.ackAction, title: "Acknowledge", options: [.authenticationRequired])
    let mute = UNNotificationAction(identifier: DmShared.muteAction, title: "Mute 1 h", options: [.authenticationRequired])
    let category = UNNotificationCategory(identifier: DmShared.alertCategory, actions: [ack, mute], intentIdentifiers: [], options: [])
    UNUserNotificationCenter.current().setNotificationCategories([category])
  }
}
