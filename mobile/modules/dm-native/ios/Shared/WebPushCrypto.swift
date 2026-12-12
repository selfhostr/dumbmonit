import CryptoKit
import Foundation

/// Decrypts a Web Push message body: RFC 8291 (message encryption for Web
/// Push) over RFC 8188 (`Content-Encoding: aes128gcm`). Pure, unit tested
/// against RFC 8291 Appendix A and a body in the server's layout
/// (`web-push-native` writes the exact record size: plaintext + 17).
enum WebPushCrypto {
  enum Failure: Error, Equatable {
    case invalidBody
    case invalidKeys
    case decryption
    case padding
  }

  private static let headerFixed = 21 // salt 16 + rs 4 + idlen 1
  private static let keyLength = 65
  private static let tagLength = 16
  private static let maxBody = 64 * 1024

  static func decrypt(body: Data, privateKey: P256.KeyAgreement.PrivateKey, auth: Data) throws -> Data {
    let bytes = [UInt8](body)
    guard bytes.count >= headerFixed + keyLength + tagLength + 1, bytes.count <= maxBody else {
      throw Failure.invalidBody
    }
    guard auth.count == 16 else { throw Failure.invalidKeys }

    let salt = Data(bytes[0..<16])
    let recordSize = Int(bytes[16]) << 24 | Int(bytes[17]) << 16 | Int(bytes[18]) << 8 | Int(bytes[19])
    guard Int(bytes[20]) == keyLength else { throw Failure.invalidBody }
    guard recordSize >= tagLength + 2 else { throw Failure.invalidBody }
    let senderPublicBytes = Data(bytes[headerFixed..<(headerFixed + keyLength)])

    // Refuses points that are not on the curve.
    guard let senderPublic = try? P256.KeyAgreement.PublicKey(x963Representation: senderPublicBytes) else {
      throw Failure.invalidKeys
    }
    let receiverPublic = privateKey.publicKey.x963Representation
    let shared: SharedSecret
    do {
      shared = try privateKey.sharedSecretFromKeyAgreement(with: senderPublic)
    } catch {
      throw Failure.invalidKeys
    }
    let ecdhSecret = shared.withUnsafeBytes { Data($0) }

    // RFC 8291 §3.3-3.4
    let prkKey = hmac(key: auth, data: ecdhSecret)
    var keyInfo = Data("WebPush: info".utf8)
    keyInfo.append(0)
    keyInfo.append(receiverPublic)
    keyInfo.append(senderPublicBytes)
    keyInfo.append(1)
    let ikm = hmac(key: prkKey, data: keyInfo)

    // RFC 8188 §2.2-2.3
    let prk = hmac(key: salt, data: ikm)
    let cek = hmac(key: prk, data: Data("Content-Encoding: aes128gcm".utf8) + Data([0, 1])).prefix(16)
    let baseNonce = [UInt8](hmac(key: prk, data: Data("Content-Encoding: nonce".utf8) + Data([0, 1])).prefix(12))
    let key = SymmetricKey(data: cek)

    var output = Data()
    var position = headerFixed + keyLength
    var sequence: UInt64 = 0
    while position < bytes.count {
      let end = bytes.count - position > recordSize ? position + recordSize : bytes.count
      let last = end == bytes.count
      let record = bytes[position..<end]
      guard record.count > tagLength else { throw Failure.invalidBody }

      let plain: Data
      do {
        let box = try AES.GCM.SealedBox(
          nonce: AES.GCM.Nonce(data: nonce(base: baseNonce, sequence: sequence)),
          ciphertext: Data(record.dropLast(tagLength)),
          tag: Data(record.suffix(tagLength))
        )
        plain = try AES.GCM.open(box, using: key)
      } catch {
        throw Failure.decryption
      }
      output.append(try unpad([UInt8](plain), last: last))
      position = end
      sequence += 1
    }
    return output
  }

  /// Strips the padding: zeros, then the delimiter (2 on the last record, 1 before).
  static func unpad(_ plain: [UInt8], last: Bool) throws -> Data {
    var index = plain.count - 1
    while index >= 0 && plain[index] == 0 { index -= 1 }
    guard index >= 0 else { throw Failure.padding }
    guard plain[index] == (last ? 2 : 1) else { throw Failure.padding }
    return Data(plain[0..<index])
  }

  static func nonce(base: [UInt8], sequence: UInt64) -> Data {
    var nonce = base
    for i in 0..<8 {
      nonce[4 + i] ^= UInt8((sequence >> (8 * UInt64(7 - i))) & 0xff)
    }
    return Data(nonce)
  }

  private static func hmac(key: Data, data: Data) -> Data {
    Data(HMAC<SHA256>.authenticationCode(for: data, using: SymmetricKey(data: key)))
  }
}
