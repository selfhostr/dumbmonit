import Foundation
import UserNotifications

/// Performs Acknowledge / Mute 1 h without JS: `POST {server}/api/alerts/{fingerprint}/ack`
/// with the server's stored Bearer token and pin (mute = ack for 3600 s, like
/// the server's own "Snooze 1 h" notification link).
enum AlertActionPerformer {
  static let muteSeconds = 3600

  static func perform(action: String, alertId: String, serverId: String?, completion: @escaping (Bool) -> Void) {
    guard
      let server = serverId ?? SharedKeychain.string(DmShared.activeServerKey),
      let base = SharedKeychain.string(DmShared.urlKey(server)),
      let token = SharedKeychain.string(DmShared.tokenKey(server)),
      let url = ackURL(base: base, alertId: alertId)
    else {
      completion(false)
      return
    }
    let body = action == "mute" ? "{\"duration_secs\":\(muteSeconds)}" : "{}"
    let request = PinnedRequest(
      url: url,
      method: "POST",
      headers: [
        "Authorization": "Bearer \(token)",
        "Content-Type": "application/json",
        "Accept": "application/json",
        "X-Requested-With": "DumbMonit",
      ],
      body: body,
      timeout: 20,
      pin: SharedKeychain.string(DmShared.pinKey(server))
    )
    PinnedFetcher.fetch(request) { result in
      if case .success(let response) = result, (200..<300).contains(response.status) {
        completion(true)
      } else {
        completion(false)
      }
    }
  }

  /// `{base}/api/alerts/{fingerprint}/ack`, the fingerprint as one path segment.
  static func ackURL(base: String, alertId: String) -> String? {
    var allowed = CharacterSet.urlPathAllowed
    allowed.remove(charactersIn: "/?#%")
    guard let segment = alertId.addingPercentEncoding(withAllowedCharacters: allowed), !segment.isEmpty else { return nil }
    var root = base.trimmingCharacters(in: .whitespacesAndNewlines)
    while root.hasSuffix("/") { root.removeLast() }
    guard !root.isEmpty else { return nil }
    return "\(root)/api/alerts/\(segment)/ack"
  }

  /// Local notice when the action could not reach the server.
  static func notifyFailure() {
    let content = UNMutableNotificationContent()
    content.title = DmShared.genericTitle
    content.body = "The action did not reach the server. Open the app to retry."
    let request = UNNotificationRequest(identifier: "dm.action-failed", content: content, trigger: nil)
    UNUserNotificationCenter.current().add(request)
  }
}
