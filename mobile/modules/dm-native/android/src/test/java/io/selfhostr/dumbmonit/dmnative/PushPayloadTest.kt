package io.selfhostr.dumbmonit.dmnative

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PushPayloadTest {
  @Test
  fun prefersAlertIdAndReadsTheServer() {
    val payload = PushPayload.parse(
      """{"title":"Warning · nas01","body":"Disk","url":"/alerts","tag":"fp","alert_id":"fp2","server_id":"home","target_id":12,"resolved":true}""",
    )!!
    assertEquals("fp2", payload.alertId)
    assertEquals("home", payload.serverId)
    assertEquals("12", payload.targetId)
    assertTrue(payload.resolved)
  }

  @Test
  fun fallsBackToTheTag() {
    val payload = PushPayload.parse("""{"title":"Critical · db","tag":"abc"}""")!!
    assertEquals("abc", payload.alertId)
    assertEquals("", payload.body)
    assertNull(payload.serverId)
  }

  @Test
  fun refusesWithoutTitle() {
    assertNull(PushPayload.parse("""{"body":"x"}"""))
    assertNull(PushPayload.parse("not json"))
  }

  @Test
  fun parsesTheWidgetSnapshot() {
    val snapshot = WidgetSnapshot.parse(
      """{"status":"critical","openAlerts":2,"alerts":[{"id":"x","title":"Down","severity":"critical"}],"updatedAt":1765000000000,"labels":{"openAlerts":"alertes"}}""",
    )
    assertNotNull(snapshot)
    assertEquals(2, snapshot!!.openAlerts)
    assertEquals("Down", snapshot.alerts.first().title)
    assertEquals(1765000000000L, snapshot.updatedAt)
    assertEquals("alertes", snapshot.openAlertsLabel)
    assertNull(WidgetSnapshot.parse("""{"status":"ok"}"""))
  }
}
