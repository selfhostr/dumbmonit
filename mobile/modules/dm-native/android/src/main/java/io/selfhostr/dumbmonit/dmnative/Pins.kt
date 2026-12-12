package io.selfhostr.dumbmonit.dmnative

import java.security.MessageDigest
import java.security.cert.X509Certificate

/**
 * Public key pins: base64(SHA-256(SubjectPublicKeyInfo DER)), the format the
 * server computes for its certificate (`sha256//` prefix accepted, as curl's
 * `--pinnedpubkey` writes it). The key survives certificate renewals.
 * Pure JVM code, unit tested.
 */
object Pins {
  const val PREFIX = "sha256//"

  /** The 32-byte digest carried by a pin; null when the text is not a pin. */
  fun digest(pin: String): ByteArray? {
    val text = pin.trim().removePrefix(PREFIX)
    return B64.decode(text)?.takeIf { it.size == 32 }
  }

  /** The pin of a SubjectPublicKeyInfo DER (`certificate.publicKey.encoded`). */
  fun of(spki: ByteArray): String = B64.encode(MessageDigest.getInstance("SHA-256").digest(spki))

  fun of(certificate: X509Certificate): String = of(certificate.publicKey.encoded)

  /** True only when the certificate's public key is the pinned one. */
  fun matches(pin: String, certificate: X509Certificate): Boolean {
    val expected = digest(pin) ?: return false
    val actual = MessageDigest.getInstance("SHA-256").digest(certificate.publicKey.encoded)
    return MessageDigest.isEqual(expected, actual)
  }
}
