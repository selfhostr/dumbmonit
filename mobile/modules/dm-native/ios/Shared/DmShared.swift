import Foundation

/// Identifiers shared by the app, the Notification Service Extension and the
/// widget. Also copied into the NSE target by `plugins/with-dm-native.js`.
enum DmShared {
  /// App Group, also used as the Keychain access group (Apple accepts an
  /// application group identifier there, no team prefix needed). The config
  /// plugin writes it into each target's Info.plist as `DmAppGroup`.
  static var appGroup: String {
    (Bundle.main.object(forInfoDictionaryKey: "DmAppGroup") as? String) ?? "group.io.selfhostr.dumbmonit"
  }

  /// Keychain service of the values written by `secureSet`.
  static let secureService = "io.selfhostr.dumbmonit.secure"
  /// Keychain service of the Web Push keys.
  static let pushService = "io.selfhostr.dumbmonit.push"
  static let pushKeysAccount = "webpush.keys"

  /// Notification category carrying the Acknowledge / Mute 1 h buttons.
  static let alertCategory = "dm.alert"
  static let ackAction = "dm.ack"
  static let muteAction = "dm.mute"

  /// Secure keys written by the app (multi-server layout).
  static let activeServerKey = "servers:active"
  static func urlKey(_ server: String) -> String { "server:\(server):url" }
  static func tokenKey(_ server: String) -> String { "server:\(server):token" }
  static func pinKey(_ server: String) -> String { "server:\(server):pin" }

  /// Shown when a push cannot be decrypted.
  static let genericTitle = "DumbMonit"
  static let genericBody = "New alert"
}

/// base64url without padding, as browsers encode `p256dh` and `auth`.
enum Base64URL {
  static func encode(_ data: Data) -> String {
    data.base64EncodedString()
      .replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  /// Accepts the standard and the URL-safe alphabets, padding optional.
  static func decode(_ text: String) -> Data? {
    var value = text.trimmingCharacters(in: .whitespacesAndNewlines)
      .replacingOccurrences(of: "-", with: "+")
      .replacingOccurrences(of: "_", with: "/")
      .replacingOccurrences(of: "=", with: "")
    let remainder = value.count % 4
    if remainder == 1 { return nil }
    if remainder > 0 { value += String(repeating: "=", count: 4 - remainder) }
    return Data(base64Encoded: value)
  }
}
