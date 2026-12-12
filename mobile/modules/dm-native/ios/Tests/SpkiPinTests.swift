import XCTest

@testable import DmNative

final class SpkiPinTests: XCTestCase {
  // Self-signed certificates (CN=nas.lan); expected pins computed with
  // `openssl x509 -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | base64`.
  private let ecCertificate = Data(base64Encoded:
    "MIIBejCCAR+gAwIBAgIUKokUf9zEnGev94wrrFCu775/UKcwCgYIKoZIzj0EAwIwEjEQMA4GA1UEAwwHbmFzLmxhbjAeFw0yNjEyMTIxODEwMTFaFw0zNjEyMDkxODEwMTFaMBIxEDAOBgNVBAMMB25hcy5sYW4wWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAQF1kXG4idPkaiOaJCoaeQDSnhYZZYA6EZ/+dHmxClwwtYKUT/3JXQRhOp/y/sT2NqTfrr9m8epcQcpFNIRC6P4o1MwUTAdBgNVHQ4EFgQU+9DsGlCp1M+JbtPDqOi/4WUt8gYwHwYDVR0jBBgwFoAU+9DsGlCp1M+JbtPDqOi/4WUt8gYwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEA4bM/M8G+SIwLRHhJZ7sTh/OUOL0DqNsznqdeFT0ZMkECIQDKBfAfndjLdfwlFe6K4Ou2qtlD4T3n8KesJ5kWlOwLsA=="
  )!
  private let ecPin = "jD4b6MmE0Z+WypxqfkQdgnvUcXjGpDm9FmJH6M4G4zg="

  private let rsaCertificate = Data(base64Encoded:
    "MIIDBTCCAe2gAwIBAgIUDqxyyFpLevniTG2FudjMmPPQBLswDQYJKoZIhvcNAQELBQAwEjEQMA4GA1UEAwwHbmFzLmxhbjAeFw0yNjEyMTIxODEwMTRaFw0zNjEyMDkxODEwMTRaMBIxEDAOBgNVBAMMB25hcy5sYW4wggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQDBXIZRY5tLo7KaS+sg7X41ndjQglt8KViqfVqutPDX2B2quJo9Hv+l5V0/kFmewp9U2uOj3qx6hvfMOeQUIjBtvwYGWvkQ0+gt7jfMuCSDLH5sY8ffwZbhxdYG1JK8xuKLxSmXXmfcbWogvFnkNkgm5At3WgL9GOZeNcGgoQTTWR1s4gE2o2dlm1+F80/yjMEhRgBNG3OhEe56z+dCSRwwobOL0ZSCmSwkBWty5pGbnuhhvUdGx3YWbN503yCecB+tg6UKn8/KIzXWRhDs/anN0Lv9VEwZFC6WGaJQdFMDMu9y99aciO8i14GEhhrhymIgtoXyLXZvI2QciJLakIrVAgMBAAGjUzBRMB0GA1UdDgQWBBS9CY91vOEi/UIN1CT2WERMK4/x0TAfBgNVHSMEGDAWgBS9CY91vOEi/UIN1CT2WERMK4/x0TAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3DQEBCwUAA4IBAQAkQsWgwJZQDhYIhZ9v7XShIbLS4BK5/93d9d9d46UUmxj8Q6zeDOdm8HV+xpNXE4c7hWjFKKRz3iWZvSxijyhrUojwXsNMURFZk24Y2Ro0DR9ftno/VvIWkeiOfFI+ju72xDRGiWlB7Qle3qZRVv3cshyalYmYK7jWPl7eItbWJV0Z76DjJSo/RtFwUbNDhfJHrAwIGTtUQ0DcvourMcfdiSbXdQwuj1XtdkMF2D7lomP4BYLq7GkJRQkEjvK7T3spwLpbLPgX/9n1aPJtGRDwIh+UeN5CfkcK1DlapOI2fqnKxC729VB1x0ERKzA2330GF3gNuswKzMvgttxrodTZ"
  )!
  private let rsaPin = "e+jQMHN9eKDgi2ItlbvYMvGqcH/WgzRdZOBskckpXls="

  func testHashesTheSubjectPublicKeyInfo() {
    XCTAssertEqual(SpkiPin.pin(ofCertificate: ecCertificate), ecPin)
    XCTAssertEqual(SpkiPin.pin(ofCertificate: rsaCertificate), rsaPin)
  }

  func testMatchesWithOrWithoutTheCurlPrefix() {
    XCTAssertTrue(SpkiPin.matches(pin: ecPin, certificate: ecCertificate))
    XCTAssertTrue(SpkiPin.matches(pin: "sha256//" + rsaPin, certificate: rsaCertificate))
  }

  func testRefusesAnotherKey() {
    XCTAssertFalse(SpkiPin.matches(pin: rsaPin, certificate: ecCertificate))
    XCTAssertFalse(SpkiPin.matches(pin: ecPin, certificate: rsaCertificate))
  }

  func testRefusesMalformedPinsAndCertificates() {
    XCTAssertNil(SpkiPin.digest(ofPin: "not a pin"))
    XCTAssertNil(SpkiPin.digest(ofPin: "c2hvcnQ="))
    XCTAssertFalse(SpkiPin.matches(pin: "", certificate: ecCertificate))
    XCTAssertNil(SpkiPin.subjectPublicKeyInfo(ofCertificate: ecCertificate.prefix(40)))
    XCTAssertNil(SpkiPin.subjectPublicKeyInfo(ofCertificate: Data()))
  }
}
