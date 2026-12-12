import CryptoKit
import XCTest

@testable import DmNative

final class WebPushCryptoTests: XCTestCase {
  private func b64(_ text: String) -> Data { Base64URL.decode(text)! }

  // RFC 8291, section 5 and Appendix A (record size 4096).
  private lazy var receiverPublic = b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
  private lazy var receiverPrivate = try! P256.KeyAgreement.PrivateKey(rawRepresentation: b64("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94"))
  private lazy var auth = b64("BTBZMqHH6r4Tts7J_aSIgg")
  private lazy var rfcBody = b64(
    "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
  )

  // Same recipient, body laid out as the server's web-push-native writes it:
  // record size = plaintext + 17 (not 4096), delimiter 0x02, no padding.
  private lazy var serverBody = b64(
    "AAECAwQFBgcICQoLDA0ODwAAAOdBBP4z9KsN6nGRTbVYI/c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A9NTdDWyteh8+eUrL6N6nQK39xB4+uTI7uRGeunLlOdNwflk0ZB43pkOHu7FUvVQZN6VH3AJw2DTxKIMJ+uOkrf4KehazVd87jZYNeVL1FXzlV183ATs+3FWZ0eqxqhXVhmHbRnMra+7GPah8ynXhHGkPSKy9IpixeETSPhjXtw0RaCrnXQXeREcOCBrSKNbWLic3ImnDtxzDxIRnnw7qdJtUDHv4TX7IC2oJU/ERRMpwc6TXTrnLOS0GpXtKRO/lMm4gQxcQEkAdShMN5IwOIGvkfDkEmY3s1z9DDPdBLAfR5+kSOyufI="
  )
  private let serverPlaintext =
    "{\"title\":\"Critical · NAS\",\"body\":\"Disk full\",\"url\":\"/alerts\",\"tag\":\"fp1\",\"severity\":\"critical\","
    + "\"resolved\":false,\"timestamp\":1764000000000,\"actions\":[{\"action\":\"ack\",\"title\":\"Acknowledge\",\"url\":\"/alerts/ack?t=x\"}]}"

  func testDerivesThePublishedReceiverKey() {
    XCTAssertEqual(receiverPrivate.publicKey.x963Representation, receiverPublic)
  }

  func testDecryptsTheRfc8291Example() throws {
    let plain = try WebPushCrypto.decrypt(body: rfcBody, privateKey: receiverPrivate, auth: auth)
    XCTAssertEqual(String(data: plain, encoding: .utf8), "When I grow up, I want to be a watermelon")
  }

  func testDecryptsTheServerLayoutWithAnExactRecordSize() throws {
    let plain = try WebPushCrypto.decrypt(body: serverBody, privateKey: receiverPrivate, auth: auth)
    XCTAssertEqual(String(data: plain, encoding: .utf8), serverPlaintext)
    let payload = try XCTUnwrap(PushPayload.parse(plain))
    XCTAssertEqual(payload.title, "Critical · NAS")
    XCTAssertEqual(payload.alertId, "fp1")
  }

  func testRefusesAnotherAuthSecret() {
    var other = auth
    other[other.startIndex] ^= 1
    XCTAssertThrowsError(try WebPushCrypto.decrypt(body: serverBody, privateKey: receiverPrivate, auth: other))
  }

  func testRefusesATamperedBody() {
    var tampered = serverBody
    tampered[tampered.index(before: tampered.endIndex)] ^= 1
    XCTAssertThrowsError(try WebPushCrypto.decrypt(body: tampered, privateKey: receiverPrivate, auth: auth))
  }

  func testRefusesAnotherRecipientKey() {
    XCTAssertThrowsError(try WebPushCrypto.decrypt(body: serverBody, privateKey: P256.KeyAgreement.PrivateKey(), auth: auth))
  }

  func testRefusesATruncatedHeader() {
    XCTAssertThrowsError(try WebPushCrypto.decrypt(body: serverBody.prefix(60), privateKey: receiverPrivate, auth: auth))
  }

  func testRefusesAPointOffTheCurve() {
    var bad = serverBody
    bad[bad.startIndex + 21 + 64] ^= 1 // last byte of the sender key
    XCTAssertThrowsError(try WebPushCrypto.decrypt(body: bad, privateKey: receiverPrivate, auth: auth))
  }

  func testUnpadsOnlyWithTheRightDelimiter() throws {
    XCTAssertEqual(try WebPushCrypto.unpad([0x61, 0x02, 0, 0], last: true), Data([0x61]))
    XCTAssertEqual(try WebPushCrypto.unpad([0x61, 0x01], last: false), Data([0x61]))
    XCTAssertThrowsError(try WebPushCrypto.unpad([0x61, 0x01], last: true))
    XCTAssertThrowsError(try WebPushCrypto.unpad([0, 0], last: true))
  }
}
