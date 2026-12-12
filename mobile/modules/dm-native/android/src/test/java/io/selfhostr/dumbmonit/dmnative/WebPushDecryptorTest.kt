package io.selfhostr.dumbmonit.dmnative

import java.security.GeneralSecurityException
import java.security.KeyPairGenerator
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class WebPushDecryptorTest {
    private fun b64u(text: String): ByteArray = Base64.getUrlDecoder().decode(text)

    // RFC 8291, section 5 and Appendix A (record size 4096).
    private val uaPublic = b64u("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
    private val uaPrivate = P256.privateKey(b64u("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94"))
    private val auth = b64u("BTBZMqHH6r4Tts7J_aSIgg")
    private val rfcBody = b64u(
        "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
    )

    // Same recipient, body laid out as the server's web-push-native writes it:
    // record size = plaintext + 17 (not 4096), delimiter 0x02, no padding.
    private val serverBody = Base64.getDecoder().decode(
        "AAECAwQFBgcICQoLDA0ODwAAAOdBBP4z9KsN6nGRTbVYI/c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A9NTdDWyteh8+eUrL6N6nQK39xB4+uTI7uRGeunLlOdNwflk0ZB43pkOHu7FUvVQZN6VH3AJw2DTxKIMJ+uOkrf4KehazVd87jZYNeVL1FXzlV183ATs+3FWZ0eqxqhXVhmHbRnMra+7GPah8ynXhHGkPSKy9IpixeETSPhjXtw0RaCrnXQXeREcOCBrSKNbWLic3ImnDtxzDxIRnnw7qdJtUDHv4TX7IC2oJU/ERRMpwc6TXTrnLOS0GpXtKRO/lMm4gQxcQEkAdShMN5IwOIGvkfDkEmY3s1z9DDPdBLAfR5+kSOyufI=",
    )
    private val serverPlaintext =
        "{\"title\":\"Critical · NAS\",\"body\":\"Disk full\",\"url\":\"/alerts\",\"tag\":\"fp1\",\"severity\":\"critical\"," +
            "\"resolved\":false,\"timestamp\":1764000000000,\"actions\":[{\"action\":\"ack\",\"title\":\"Acknowledge\",\"url\":\"/alerts/ack?t=x\"}]}"

    @Test
    fun decryptsTheRfc8291Example() {
        val plain = WebPushDecryptor.decrypt(rfcBody, uaPrivate, uaPublic, auth)
        assertEquals("When I grow up, I want to be a watermelon", String(plain, Charsets.UTF_8))
    }

    @Test
    fun decryptsTheServerLayoutWithAnExactRecordSize() {
        val plain = WebPushDecryptor.decrypt(serverBody, uaPrivate, uaPublic, auth)
        assertEquals(serverPlaintext, String(plain, Charsets.UTF_8))
    }

    @Test
    fun refusesAnotherAuthSecret() {
        val other = auth.copyOf().also { it[0] = (it[0].toInt() xor 1).toByte() }
        assertThrows(GeneralSecurityException::class.java) {
            WebPushDecryptor.decrypt(serverBody, uaPrivate, uaPublic, other)
        }
    }

    @Test
    fun refusesATamperedBody() {
        val tampered = serverBody.copyOf().also { it[it.size - 1] = (it[it.size - 1].toInt() xor 1).toByte() }
        assertThrows(GeneralSecurityException::class.java) {
            WebPushDecryptor.decrypt(tampered, uaPrivate, uaPublic, auth)
        }
    }

    @Test
    fun refusesAnotherRecipientKey() {
        // A device with several servers tries each key: the wrong one must fail cleanly.
        val generator = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }
        val pair = generator.generateKeyPair()
        assertThrows(GeneralSecurityException::class.java) {
            WebPushDecryptor.decrypt(serverBody, pair.private, P256.uncompressed(pair.public as ECPublicKey), auth)
        }
    }

    @Test
    fun refusesATruncatedHeader() {
        assertThrows(GeneralSecurityException::class.java) {
            WebPushDecryptor.decrypt(serverBody.copyOf(60), uaPrivate, uaPublic, auth)
        }
    }

    @Test
    fun refusesAPointOffTheCurve() {
        val bad = uaPublic.copyOf().also { it[64] = (it[64].toInt() xor 1).toByte() }
        assertThrows(GeneralSecurityException::class.java) { P256.publicKey(bad) }
    }

    @Test
    fun encodesPublicKeysAsUncompressedPoints() {
        val key = P256.publicKey(uaPublic) as ECPublicKey
        assertArrayEquals(uaPublic, P256.uncompressed(key))
    }
}
