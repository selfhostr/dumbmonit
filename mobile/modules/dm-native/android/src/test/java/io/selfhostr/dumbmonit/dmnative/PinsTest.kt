package io.selfhostr.dumbmonit.dmnative

import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PinsTest {
  // Self-signed certificates (CN=nas.lan); expected pins computed with
  // `openssl x509 -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | base64`.
  private val ecCertificate = certificate(
    "MIIBejCCAR+gAwIBAgIUKokUf9zEnGev94wrrFCu775/UKcwCgYIKoZIzj0EAwIwEjEQMA4GA1UEAwwHbmFzLmxhbjAeFw0yNjEyMTIxODEwMTFaFw0zNjEyMDkxODEwMTFaMBIxEDAOBgNVBAMMB25hcy5sYW4wWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAQF1kXG4idPkaiOaJCoaeQDSnhYZZYA6EZ/+dHmxClwwtYKUT/3JXQRhOp/y/sT2NqTfrr9m8epcQcpFNIRC6P4o1MwUTAdBgNVHQ4EFgQU+9DsGlCp1M+JbtPDqOi/4WUt8gYwHwYDVR0jBBgwFoAU+9DsGlCp1M+JbtPDqOi/4WUt8gYwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEA4bM/M8G+SIwLRHhJZ7sTh/OUOL0DqNsznqdeFT0ZMkECIQDKBfAfndjLdfwlFe6K4Ou2qtlD4T3n8KesJ5kWlOwLsA==",
  )
  private val ecPin = "jD4b6MmE0Z+WypxqfkQdgnvUcXjGpDm9FmJH6M4G4zg="

  private val rsaCertificate = certificate(
    "MIIDBTCCAe2gAwIBAgIUDqxyyFpLevniTG2FudjMmPPQBLswDQYJKoZIhvcNAQELBQAwEjEQMA4GA1UEAwwHbmFzLmxhbjAeFw0yNjEyMTIxODEwMTRaFw0zNjEyMDkxODEwMTRaMBIxEDAOBgNVBAMMB25hcy5sYW4wggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQDBXIZRY5tLo7KaS+sg7X41ndjQglt8KViqfVqutPDX2B2quJo9Hv+l5V0/kFmewp9U2uOj3qx6hvfMOeQUIjBtvwYGWvkQ0+gt7jfMuCSDLH5sY8ffwZbhxdYG1JK8xuKLxSmXXmfcbWogvFnkNkgm5At3WgL9GOZeNcGgoQTTWR1s4gE2o2dlm1+F80/yjMEhRgBNG3OhEe56z+dCSRwwobOL0ZSCmSwkBWty5pGbnuhhvUdGx3YWbN503yCecB+tg6UKn8/KIzXWRhDs/anN0Lv9VEwZFC6WGaJQdFMDMu9y99aciO8i14GEhhrhymIgtoXyLXZvI2QciJLakIrVAgMBAAGjUzBRMB0GA1UdDgQWBBS9CY91vOEi/UIN1CT2WERMK4/x0TAfBgNVHSMEGDAWgBS9CY91vOEi/UIN1CT2WERMK4/x0TAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3DQEBCwUAA4IBAQAkQsWgwJZQDhYIhZ9v7XShIbLS4BK5/93d9d9d46UUmxj8Q6zeDOdm8HV+xpNXE4c7hWjFKKRz3iWZvSxijyhrUojwXsNMURFZk24Y2Ro0DR9ftno/VvIWkeiOfFI+ju72xDRGiWlB7Qle3qZRVv3cshyalYmYK7jWPl7eItbWJV0Z76DjJSo/RtFwUbNDhfJHrAwIGTtUQ0DcvourMcfdiSbXdQwuj1XtdkMF2D7lomP4BYLq7GkJRQkEjvK7T3spwLpbLPgX/9n1aPJtGRDwIh+UeN5CfkcK1DlapOI2fqnKxC729VB1x0ERKzA2330GF3gNuswKzMvgttxrodTZ",
  )
  private val rsaPin = "e+jQMHN9eKDgi2ItlbvYMvGqcH/WgzRdZOBskckpXls="

  private fun certificate(base64: String): X509Certificate =
    CertificateFactory.getInstance("X.509")
      .generateCertificate(Base64.getDecoder().decode(base64).inputStream()) as X509Certificate

  @Test
  fun hashesTheSubjectPublicKeyInfo() {
    assertEquals(ecPin, Pins.of(ecCertificate))
    assertEquals(rsaPin, Pins.of(rsaCertificate))
  }

  @Test
  fun matchesWithOrWithoutTheCurlPrefix() {
    assertTrue(Pins.matches(ecPin, ecCertificate))
    assertTrue(Pins.matches("sha256//$rsaPin", rsaCertificate))
  }

  @Test
  fun refusesAnotherKey() {
    assertFalse(Pins.matches(rsaPin, ecCertificate))
    assertFalse(Pins.matches(ecPin, rsaCertificate))
  }

  @Test
  fun refusesMalformedPins() {
    assertNull(Pins.digest("not a pin"))
    assertNull(Pins.digest("c2hvcnQ="))
    assertFalse(Pins.matches("", ecCertificate))
  }

  @Test
  fun base64RoundTripsBothAlphabets() {
    val bytes = ByteArray(256) { it.toByte() }
    assertEquals(Base64.getEncoder().encodeToString(bytes), B64.encode(bytes))
    assertEquals(Base64.getUrlEncoder().withoutPadding().encodeToString(bytes), B64.encodeUrl(bytes))
    assertArrayEquals(bytes, B64.decode(B64.encode(bytes)))
    assertArrayEquals(bytes, B64.decode(B64.encodeUrl(bytes)))
    for (size in 0..5) {
      val chunk = bytes.copyOf(size)
      assertArrayEquals(chunk, B64.decode(B64.encodeUrl(chunk)))
    }
    assertNull(B64.decode("a*b="))
  }

  @Test
  fun buildsTheAckUrl() {
    assertEquals(
      "https://nas.lan:8080/dm/api/alerts/a%2Fb%20c/ack",
      AlertActions.ackUrl("https://nas.lan:8080/dm/", "a/b c"),
    )
    assertNull(AlertActions.ackUrl("", "x"))
  }
}
