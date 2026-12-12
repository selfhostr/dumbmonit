import CryptoKit
import Foundation
import Security

/// Generic-password items in the App Group's access group, readable after the
/// first unlock (the NSE runs while the phone is locked) and never synced or
/// backed up to another device.
enum SharedKeychain {
  enum Failure: Error { case status(OSStatus) }

  private static var useAccessGroup = true

  private static func query(service: String, account: String) -> [String: Any] {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
    if useAccessGroup {
      query[kSecAttrAccessGroup as String] = DmShared.appGroup
    }
    return query
  }

  /// A build without the App Group entitlement (simulator, unsigned dev
  /// build) gets errSecMissingEntitlement: fall back to the app's own group.
  private static func run(_ body: () -> OSStatus) -> OSStatus {
    var status = body()
    if status == errSecMissingEntitlement && useAccessGroup {
      useAccessGroup = false
      status = body()
    }
    return status
  }

  static func set(_ value: Data, service: String, account: String) throws {
    let status = run {
      let base = query(service: service, account: account)
      let attributes: [String: Any] = [
        kSecValueData as String: value,
        kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      ]
      let updated = SecItemUpdate(base as CFDictionary, attributes as CFDictionary)
      guard updated == errSecItemNotFound else { return updated }
      var add = base
      add.merge(attributes) { _, new in new }
      return SecItemAdd(add as CFDictionary, nil)
    }
    guard status == errSecSuccess else { throw Failure.status(status) }
  }

  static func get(service: String, account: String) throws -> Data? {
    var result: AnyObject?
    let status = run {
      var search = query(service: service, account: account)
      search[kSecReturnData as String] = true
      search[kSecMatchLimit as String] = kSecMatchLimitOne
      return SecItemCopyMatching(search as CFDictionary, &result)
    }
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess else { throw Failure.status(status) }
    return result as? Data
  }

  static func delete(service: String, account: String) throws {
    let status = run { SecItemDelete(query(service: service, account: account) as CFDictionary) }
    guard status == errSecSuccess || status == errSecItemNotFound else { throw Failure.status(status) }
  }

  // MARK: values written by secureSet

  static func string(_ key: String) -> String? {
    guard let data = try? get(service: DmShared.secureService, account: key) else { return nil }
    return String(data: data, encoding: .utf8)
  }
}

/// The device's Web Push recipient keys (RFC 8291): a P-256 key pair and a
/// 16-byte auth secret. Stored as one item: private scalar (32) || auth (16).
struct PushKeyMaterial {
  let privateKey: P256.KeyAgreement.PrivateKey
  let auth: Data

  /// Uncompressed point, 65 bytes (`p256dh`).
  var publicKey: Data { privateKey.publicKey.x963Representation }

  static func load() -> PushKeyMaterial? {
    guard
      let raw = try? SharedKeychain.get(service: DmShared.pushService, account: DmShared.pushKeysAccount),
      raw.count == 48,
      let key = try? P256.KeyAgreement.PrivateKey(rawRepresentation: raw.prefix(32))
    else { return nil }
    return PushKeyMaterial(privateKey: key, auth: Data(raw.suffix(16)))
  }

  /// Existing keys, or new ones: the server's stored subscription stays
  /// decryptable across re-registrations.
  static func loadOrCreate() throws -> PushKeyMaterial {
    if let existing = load() { return existing }
    let key = P256.KeyAgreement.PrivateKey()
    var auth = Data(count: 16)
    let status = auth.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 16, $0.baseAddress!) }
    guard status == errSecSuccess else { throw SharedKeychain.Failure.status(status) }
    try SharedKeychain.set(key.rawRepresentation + auth, service: DmShared.pushService, account: DmShared.pushKeysAccount)
    return PushKeyMaterial(privateKey: key, auth: auth)
  }

  static func delete() {
    try? SharedKeychain.delete(service: DmShared.pushService, account: DmShared.pushKeysAccount)
  }
}
