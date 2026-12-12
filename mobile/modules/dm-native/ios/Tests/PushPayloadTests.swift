import XCTest

@testable import DmNative

final class PushPayloadTests: XCTestCase {
  func testPrefersAlertIdAndReadsTheServer() throws {
    let json = #"{"title":"Warning · nas01","body":"Disk","url":"/alerts","tag":"fp","alert_id":"fp2","server_id":"home","target_id":12,"resolved":true}"#
    let payload = try XCTUnwrap(PushPayload.parse(Data(json.utf8)))
    XCTAssertEqual(payload.alertId, "fp2")
    XCTAssertEqual(payload.serverId, "home")
    XCTAssertEqual(payload.targetId, "12")
    XCTAssertEqual(payload.userInfo["target_id"] as? String, "12")
    XCTAssertTrue(payload.resolved)
    XCTAssertEqual(payload.userInfo["alert_id"] as? String, "fp2")
  }

  func testFallsBackToTheTag() throws {
    let payload = try XCTUnwrap(PushPayload.parse(Data(#"{"title":"Critical · db","tag":"abc"}"#.utf8)))
    XCTAssertEqual(payload.alertId, "abc")
    XCTAssertEqual(payload.body, "")
    XCTAssertNil(payload.serverId)
  }

  func testRefusesWithoutTitle() {
    XCTAssertNil(PushPayload.parse(Data(#"{"body":"x"}"#.utf8)))
    XCTAssertNil(PushPayload.parse(Data("not json".utf8)))
  }

  func testBuildsTheAckUrl() {
    XCTAssertEqual(
      AlertActionPerformer.ackURL(base: "https://nas.lan:8080/dm/", alertId: "a/b c"),
      "https://nas.lan:8080/dm/api/alerts/a%2Fb%20c/ack"
    )
    XCTAssertNil(AlertActionPerformer.ackURL(base: "", alertId: "x"))
  }

  func testWidgetSnapshotDecodes() {
    let json = #"{"status":"critical","openAlerts":2,"alerts":[{"id":"x","title":"Down","severity":"critical"}],"updatedAt":1765000000000}"#
    let snapshot = WidgetStore.decode(Data(json.utf8))
    XCTAssertEqual(snapshot?.openAlerts, 2)
    XCTAssertEqual(snapshot?.alerts.first?.title, "Down")
    XCTAssertNil(WidgetStore.decode(Data(#"{"status":"ok"}"#.utf8)))
  }
}
