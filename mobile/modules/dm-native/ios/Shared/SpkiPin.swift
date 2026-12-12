import CryptoKit
import Foundation

/// Public key pins: base64(SHA-256(SubjectPublicKeyInfo DER)), the format the
/// server computes for its certificate (`sha256//` prefix accepted, as curl's
/// `--pinnedpubkey` writes it). The key survives certificate renewals.
///
/// The SPKI is read straight from the certificate DER, so every key type
/// (RSA, EC, Ed25519) hashes the same way as on the server. Pure, unit tested.
enum SpkiPin {
  static let prefix = "sha256//"

  /// The 32-byte digest carried by a pin; nil when the text is not a pin.
  static func digest(ofPin pin: String) -> Data? {
    var text = pin.trimmingCharacters(in: .whitespacesAndNewlines)
    if text.hasPrefix(prefix) { text.removeFirst(prefix.count) }
    guard let digest = Base64URL.decode(text), digest.count == 32 else { return nil }
    return digest
  }

  /// base64 SHA-256 of the certificate's SubjectPublicKeyInfo.
  static func pin(ofCertificate der: Data) -> String? {
    guard let spki = subjectPublicKeyInfo(ofCertificate: der) else { return nil }
    return Data(SHA256.hash(data: spki)).base64EncodedString()
  }

  /// True only when the certificate's public key is the pinned one.
  static func matches(pin: String, certificate der: Data) -> Bool {
    guard
      let expected = digest(ofPin: pin),
      let spki = subjectPublicKeyInfo(ofCertificate: der)
    else { return false }
    let actual = Data(SHA256.hash(data: spki))
    // Constant time: compare every byte.
    var diff: UInt8 = 0
    for (a, b) in zip(expected, actual) { diff |= a ^ b }
    return diff == 0
  }

  /// The DER of `tbsCertificate.subjectPublicKeyInfo` (RFC 5280 §4.1):
  /// Certificate ::= SEQUENCE { tbsCertificate SEQUENCE { [0] version
  /// OPTIONAL, serialNumber, signature, issuer, validity, subject,
  /// subjectPublicKeyInfo, ... }, ... }
  static func subjectPublicKeyInfo(ofCertificate der: Data) -> Data? {
    let bytes = [UInt8](der)
    guard let certificate = element(bytes, at: 0), certificate.tag == 0x30 else { return nil }
    guard let tbs = element(bytes, at: certificate.contentStart), tbs.tag == 0x30 else { return nil }
    var offset = tbs.contentStart
    guard var current = element(bytes, at: offset) else { return nil }
    if current.tag == 0xA0 { // explicit version
      offset = current.end
      guard let next = element(bytes, at: offset) else { return nil }
      current = next
    }
    // serialNumber, signature, issuer, validity, subject
    let skipped: [UInt8] = [0x02, 0x30, 0x30, 0x30, 0x30]
    for tag in skipped {
      guard current.tag == tag, current.end <= tbs.end else { return nil }
      offset = current.end
      guard let next = element(bytes, at: offset) else { return nil }
      current = next
    }
    guard current.tag == 0x30, current.end <= tbs.end else { return nil }
    return Data(bytes[offset..<current.end])
  }

  private struct Element {
    let tag: UInt8
    let contentStart: Int
    let end: Int
  }

  /// One DER TLV (single-byte tags, definite lengths up to 4 bytes).
  private static func element(_ bytes: [UInt8], at offset: Int) -> Element? {
    guard offset + 2 <= bytes.count else { return nil }
    let tag = bytes[offset]
    let first = Int(bytes[offset + 1])
    var length = 0
    var header = 2
    if first < 0x80 {
      length = first
    } else {
      let count = first & 0x7f
      guard count >= 1, count <= 4, offset + 2 + count <= bytes.count else { return nil }
      for i in 0..<count { length = length << 8 | Int(bytes[offset + 2 + i]) }
      header += count
    }
    let end = offset + header + length
    guard length >= 0, end <= bytes.count else { return nil }
    return Element(tag: tag, contentStart: offset + header, end: end)
  }
}
