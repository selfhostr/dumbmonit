package io.selfhostr.dumbmonit.dmnative

import java.math.BigInteger
import java.nio.ByteBuffer
import java.security.AlgorithmParameters
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.PrivateKey
import java.security.PublicKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECFieldFp
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPrivateKeySpec
import java.security.spec.ECPublicKeySpec
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Decrypts a Web Push message body: RFC 8291 (message encryption for Web
 * Push) over RFC 8188 (`Content-Encoding: aes128gcm`).
 *
 * Written here rather than taken from Tink's `apps-webpush`: Tink only accepts
 * a header whose record size equals its configured one and covers the whole
 * body, while the DumbMonit server (`web-push-native`) writes the exact record
 * length (plaintext + 17), as RFC 8188 allows and browsers accept. Pure JVM
 * code (JCA only), unit tested against RFC 8291 Appendix A and a body in the
 * server's layout.
 */
object WebPushDecryptor {
    private const val HEADER_FIXED = 21 // salt 16 + rs 4 + idlen 1
    private const val KEY_LEN = 65
    private const val TAG_LEN = 16
    private const val MAX_BODY = 64 * 1024

    fun decrypt(body: ByteArray, uaPrivate: PrivateKey, uaPublic: ByteArray, auth: ByteArray): ByteArray {
        if (body.size < HEADER_FIXED + KEY_LEN + TAG_LEN + 1 || body.size > MAX_BODY) {
            throw GeneralSecurityException("invalid body length")
        }
        if (uaPublic.size != KEY_LEN || auth.size != 16) {
            throw GeneralSecurityException("invalid recipient keys")
        }
        val header = ByteBuffer.wrap(body)
        val salt = ByteArray(16).also { header.get(it) }
        val recordSize = header.int.toLong() and 0xffffffffL
        val idLength = header.get().toInt() and 0xff
        if (idLength != KEY_LEN) throw GeneralSecurityException("invalid key id length")
        if (recordSize < TAG_LEN + 2) throw GeneralSecurityException("invalid record size")
        val asPublic = ByteArray(KEY_LEN).also { header.get(it) }

        val ecdhSecret = KeyAgreement.getInstance("ECDH").run {
            init(uaPrivate)
            doPhase(P256.publicKey(asPublic), true)
            generateSecret()
        }
        // RFC 8291 §3.3-3.4
        val prkKey = hmac(auth, ecdhSecret)
        val ikm = hmac(prkKey, concat("WebPush: info".toByteArray(Charsets.US_ASCII), byteArrayOf(0), uaPublic, asPublic, byteArrayOf(1)))
        // RFC 8188 §2.2-2.3
        val prk = hmac(salt, ikm)
        val cek = hmac(prk, concat("Content-Encoding: aes128gcm".toByteArray(Charsets.US_ASCII), byteArrayOf(0, 1))).copyOf(16)
        val baseNonce = hmac(prk, concat("Content-Encoding: nonce".toByteArray(Charsets.US_ASCII), byteArrayOf(0, 1))).copyOf(12)

        val start = HEADER_FIXED + KEY_LEN
        val size = minOf(recordSize, Int.MAX_VALUE.toLong()).toInt()
        val out = java.io.ByteArrayOutputStream()
        var position = start
        var sequence = 0L
        while (position < body.size) {
            val end = if (body.size - position > size) position + size else body.size
            val last = end == body.size
            val record = body.copyOfRange(position, end)
            if (record.size <= TAG_LEN) throw GeneralSecurityException("record too short")
            val plain = Cipher.getInstance("AES/GCM/NoPadding").run {
                init(Cipher.DECRYPT_MODE, SecretKeySpec(cek, "AES"), GCMParameterSpec(TAG_LEN * 8, nonceFor(baseNonce, sequence)))
                doFinal(record)
            }
            out.write(unpad(plain, last))
            position = end
            sequence++
        }
        return out.toByteArray()
    }

    /** Strips the padding: zeros, then the delimiter (2 on the last record, 1 before). */
    private fun unpad(plain: ByteArray, last: Boolean): ByteArray {
        var index = plain.size - 1
        while (index >= 0 && plain[index].toInt() == 0) index--
        if (index < 0) throw GeneralSecurityException("missing padding delimiter")
        val delimiter = plain[index].toInt()
        if (delimiter != (if (last) 2 else 1)) throw GeneralSecurityException("invalid padding delimiter")
        return plain.copyOf(index)
    }

    private fun nonceFor(base: ByteArray, sequence: Long): ByteArray {
        val nonce = base.copyOf()
        for (i in 0 until 8) {
            val shift = 8 * (7 - i)
            nonce[4 + i] = (nonce[4 + i].toInt() xor ((sequence ushr shift).toInt() and 0xff)).toByte()
        }
        return nonce
    }

    private fun hmac(key: ByteArray, data: ByteArray): ByteArray =
        Mac.getInstance("HmacSHA256").run {
            init(SecretKeySpec(key, "HmacSHA256"))
            doFinal(data)
        }

    private fun concat(vararg parts: ByteArray): ByteArray {
        val out = ByteArray(parts.sumOf { it.size })
        var offset = 0
        for (part in parts) {
            part.copyInto(out, offset)
            offset += part.size
        }
        return out
    }
}

/** P-256 helpers: uncompressed points (0x04 || X || Y) and raw scalars. */
object P256 {
    val params: ECParameterSpec by lazy {
        AlgorithmParameters.getInstance("EC").run {
            init(ECGenParameterSpec("secp256r1"))
            getParameterSpec(ECParameterSpec::class.java)
        }
    }

    /** Decodes an uncompressed point, refusing points that are not on the curve. */
    fun publicKey(uncompressed: ByteArray): PublicKey {
        if (uncompressed.size != 65 || uncompressed[0].toInt() != 4) {
            throw GeneralSecurityException("not an uncompressed P-256 point")
        }
        val x = BigInteger(1, uncompressed.copyOfRange(1, 33))
        val y = BigInteger(1, uncompressed.copyOfRange(33, 65))
        val curve = params.curve
        val p = (curve.field as ECFieldFp).p
        if (x >= p || y >= p) throw GeneralSecurityException("point out of range")
        val left = y.multiply(y).mod(p)
        val right = x.pow(3).add(curve.a.multiply(x)).add(curve.b).mod(p)
        if (left != right) throw GeneralSecurityException("point not on the curve")
        return KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(ECPoint(x, y), params))
    }

    /** Private key from its 32-byte scalar (test vectors). */
    fun privateKey(scalar: ByteArray): PrivateKey =
        KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(BigInteger(1, scalar), params))

    /** The browser's `p256dh` encoding of a public key. */
    fun uncompressed(key: ECPublicKey): ByteArray {
        val out = ByteArray(65)
        out[0] = 4
        fixed32(key.w.affineX).copyInto(out, 1)
        fixed32(key.w.affineY).copyInto(out, 33)
        return out
    }

    private fun fixed32(value: BigInteger): ByteArray {
        val raw = value.toByteArray()
        return when {
            raw.size == 32 -> raw
            raw.size > 32 -> raw.copyOfRange(raw.size - 32, raw.size)
            else -> ByteArray(32 - raw.size) + raw
        }
    }
}
