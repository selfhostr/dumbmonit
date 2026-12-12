import UserNotifications

/// Notification Service Extension: decrypts the Web Push body the relay puts
/// in `userInfo["dm"]["enc"]` (base64 of the exact RFC 8291 `aes128gcm` body
/// the server posted), with the keys `registerPush` stored in the shared
/// Keychain, and replaces the generic text. On any failure the notification
/// stays generic ("New alert"): nothing readable leaks through APNs.
///
/// The relay must send `aps.mutable-content = 1` and a generic `aps.alert`.
/// Copied into the NSE target by `plugins/with-dm-native.js`, along with
/// DmShared, SharedKeychain, WebPushCrypto and PushPayload.
final class NotificationService: UNNotificationServiceExtension {
  private var contentHandler: ((UNNotificationContent) -> Void)?
  private var fallback: UNMutableNotificationContent?

  override func didReceive(
    _ request: UNNotificationRequest,
    withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
  ) {
    self.contentHandler = contentHandler
    let content = (request.content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
    let generic = Self.generic(from: content)
    fallback = generic

    guard
      let encoded = Self.encryptedBody(in: content.userInfo),
      let body = Base64URL.decode(encoded),
      let keys = PushKeyMaterial.load(),
      let plain = try? WebPushCrypto.decrypt(body: body, privateKey: keys.privateKey, auth: keys.auth),
      let payload = PushPayload.parse(plain)
    else {
      contentHandler(generic)
      return
    }

    content.title = payload.title
    content.body = payload.body
    var userInfo = content.userInfo
    userInfo.removeValue(forKey: "dm.enc")
    userInfo["dm"] = payload.userInfo
    content.userInfo = userInfo
    if let tag = payload.tag { content.threadIdentifier = tag }
    // Acknowledge / Mute 1 h only make sense on a firing alert.
    content.categoryIdentifier = (!payload.resolved && payload.alertId != nil) ? DmShared.alertCategory : ""
    contentHandler(content)
  }

  override func serviceExtensionTimeWillExpire() {
    if let contentHandler, let fallback {
      contentHandler(fallback)
    }
  }

  /// `userInfo["dm"]["enc"]`, or a flat `userInfo["dm.enc"]`.
  static func encryptedBody(in userInfo: [AnyHashable: Any]) -> String? {
    if let dm = userInfo["dm"] as? [String: Any], let enc = dm["enc"] as? String { return enc }
    return userInfo["dm.enc"] as? String
  }

  /// Same notification, generic text, ciphertext removed.
  static func generic(from content: UNMutableNotificationContent) -> UNMutableNotificationContent {
    let generic = (content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
    generic.title = DmShared.genericTitle
    generic.body = DmShared.genericBody
    generic.categoryIdentifier = ""
    var userInfo = generic.userInfo
    userInfo.removeValue(forKey: "dm")
    userInfo.removeValue(forKey: "dm.enc")
    generic.userInfo = userInfo
    return generic
  }
}
