import Foundation

/// The decrypted Web Push payload written by the server
/// (`crates/server/src/notify/webpush`, `payload_for`): `title`, `body`,
/// `url` (relative), `tag` (alert fingerprint), `severity`, `resolved`,
/// `timestamp`, optional `actions`; `alert_id`, `target_id` and `server_id`
/// when present.
struct PushPayload: Equatable {
  let title: String
  let body: String
  let url: String?
  /// Alert fingerprint: `alert_id` when sent, else `tag`.
  let alertId: String?
  let serverId: String?
  /// Monitor id (`target_id`), for Mute 1 h (a maintenance window on it).
  let targetId: String?
  let resolved: Bool
  /// Groups the notifications of one alert (resolution replaces firing).
  let tag: String?

  static func parse(_ data: Data) -> PushPayload? {
    guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
    let title = (object["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    guard !title.isEmpty else { return nil }
    let tag = text(object["tag"])
    return PushPayload(
      title: title,
      body: (object["body"] as? String) ?? "",
      url: text(object["url"]),
      alertId: text(object["alert_id"]) ?? tag,
      serverId: text(object["server_id"]),
      targetId: text(object["target_id"]),
      resolved: (object["resolved"] as? Bool) ?? false,
      tag: tag
    )
  }

  /// Non-empty string, or a number written as text.
  private static func text(_ value: Any?) -> String? {
    switch value {
    case let string as String:
      let trimmed = string.trimmingCharacters(in: .whitespacesAndNewlines)
      return trimmed.isEmpty ? nil : trimmed
    case let number as NSNumber:
      return number.stringValue
    default:
      return nil
    }
  }

  /// What the app reads back from `userInfo["dm"]` when the user taps.
  var userInfo: [String: Any] {
    var info: [String: Any] = [:]
    if let alertId { info["alert_id"] = alertId }
    if let url { info["url"] = url }
    if let serverId { info["server_id"] = serverId }
    if let targetId { info["target_id"] = targetId }
    info["resolved"] = resolved
    return info
  }
}
