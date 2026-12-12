import Foundation
import UserNotifications

/// Performs Acknowledge / Mute 1 h without JS, with the server's stored Bearer
/// token and pin:
/// - Acknowledge: `POST {server}/api/alerts/{fingerprint}/ack` (server default duration);
/// - Mute 1 h: `POST {server}/api/alerts/silences`, a one-off maintenance window
///   on the alert's monitor (`target_id`) for one hour; without a monitor id,
///   an acknowledgement of the alert for one hour.
enum AlertActionPerformer {
  static let muteSeconds = 3600

  static func perform(
    action: String,
    alertId: String,
    serverId: String?,
    targetId: String?,
    completion: @escaping (Bool) -> Void
  ) {
    guard
      let server = serverId ?? SharedKeychain.string(DmShared.activeServerKey),
      let base = SharedKeychain.string(DmShared.urlKey(server)),
      let token = SharedKeychain.string(DmShared.tokenKey(server)),
      let ack = ackURL(base: base, alertId: alertId)
    else {
      completion(false)
      return
    }
    var url = ack
    var body = "{}"
    if action == "mute" {
      if let targetId, let target = Int64(targetId), let silences = silencesURL(base: base) {
        url = silences
        body = muteBody(targetId: target, now: Date())
      } else {
        body = "{\"duration_secs\":\(muteSeconds)}"
      }
    }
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

  /// `{base}/api/alerts/silences`.
  static func silencesURL(base: String) -> String? {
    var root = base.trimmingCharacters(in: .whitespacesAndNewlines)
    while root.hasSuffix("/") { root.removeLast() }
    guard !root.isEmpty else { return nil }
    return "\(root)/api/alerts/silences"
  }

  /// Body of `POST /api/alerts/silences`: a one-hour window on the monitor, from now.
  static func muteBody(targetId: Int64, now: Date) -> String {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime]
    let object: [String: Any] = [
      "name": "Muted from the mobile app",
      "target_id": targetId,
      "schedule": [
        "kind": "once",
        "starts_at": formatter.string(from: now),
        "ends_at": formatter.string(from: now.addingTimeInterval(TimeInterval(muteSeconds))),
      ],
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: object) else { return "{}" }
    return String(decoding: data, as: UTF8.self)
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
