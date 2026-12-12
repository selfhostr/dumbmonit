package io.selfhostr.dumbmonit.dmnative

/**
 * Base64 without android.util (stubbed in unit tests) nor java.util.Base64
 * (API 26, the app supports 24). Decoding accepts both alphabets, padding
 * optional.
 */
object B64 {
  private const val STD = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
  private const val URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"

  private val reverse = IntArray(128) { -1 }.also { table ->
    STD.forEachIndexed { index, c -> table[c.code] = index }
    table['-'.code] = 62
    table['_'.code] = 63
  }

  fun encode(data: ByteArray): String = encode(data, STD, pad = true)

  /** base64url without padding, as browsers encode `p256dh` and `auth`. */
  fun encodeUrl(data: ByteArray): String = encode(data, URL, pad = false)

  private fun encode(data: ByteArray, alphabet: String, pad: Boolean): String {
    val out = StringBuilder((data.size + 2) / 3 * 4)
    var i = 0
    while (i < data.size) {
      val b0 = data[i].toInt() and 0xff
      val b1 = if (i + 1 < data.size) data[i + 1].toInt() and 0xff else 0
      val b2 = if (i + 2 < data.size) data[i + 2].toInt() and 0xff else 0
      out.append(alphabet[b0 shr 2])
      out.append(alphabet[((b0 and 3) shl 4) or (b1 shr 4)])
      if (i + 1 < data.size) out.append(alphabet[((b1 and 15) shl 2) or (b2 shr 6)]) else if (pad) out.append('=')
      if (i + 2 < data.size) out.append(alphabet[b2 and 63]) else if (pad) out.append('=')
      i += 3
    }
    return out.toString()
  }

  /** Null when the text is not base64. */
  fun decode(text: String): ByteArray? {
    val clean = text.trim().trimEnd('=')
    if (clean.length % 4 == 1) return null
    val out = java.io.ByteArrayOutputStream(clean.length * 3 / 4)
    var buffer = 0
    var bits = 0
    for (c in clean) {
      val value = if (c.code < 128) reverse[c.code] else -1
      if (value < 0) return null
      buffer = (buffer shl 6) or value
      bits += 6
      if (bits >= 8) {
        bits -= 8
        out.write((buffer shr bits) and 0xff)
      }
    }
    return out.toByteArray()
  }
}
