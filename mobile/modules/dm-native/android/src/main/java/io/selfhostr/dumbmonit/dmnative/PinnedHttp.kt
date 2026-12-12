package io.selfhostr.dumbmonit.dmnative

import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

class PinnedRequest(
  val url: String,
  val method: String = "GET",
  val headers: Map<String, String> = emptyMap(),
  val body: String? = null,
  val timeoutMs: Int = 15_000,
  val pin: String? = null,
)

class PinnedResult(val status: Int, val headers: Map<String, String>, val body: String) {
  fun toMap(): Map<String, Any> = mapOf("status" to status, "headers" to headers, "body" to body)
}

/** code: PIN_MISMATCH | NETWORK | TIMEOUT */
class PinnedFailure(val code: String, message: String) : Exception(message)

/**
 * One HTTP exchange with HttpURLConnection: no cookie handler is consulted
 * (React Native keeps its cookies in OkHttp, `CookieHandler.getDefault()` is
 * null), no cache, no redirects. With a pin, the server is trusted only if
 * its leaf certificate's public key hashes to the pin (self-signed accepted
 * through the pin only, hostname not checked: the key identifies the
 * server). Without a pin, the platform's validation applies.
 */
object PinnedHttp {
  private class PinningTrustManager(private val pin: String) : X509TrustManager {
    @Volatile var mismatch = false

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
      val leaf = chain?.firstOrNull()
      if (leaf == null || !Pins.matches(pin, leaf)) {
        mismatch = true
        throw CertificateException("PIN_MISMATCH")
      }
    }

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
      throw CertificateException("client certificates are not used")
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
  }

  private val anyHost = HostnameVerifier { _, _ -> true }

  @Throws(PinnedFailure::class)
  fun execute(request: PinnedRequest): PinnedResult {
    val url = try {
      URL(request.url)
    } catch (error: Exception) {
      throw PinnedFailure("NETWORK", "Invalid URL")
    }
    val scheme = url.protocol.lowercase()
    if (scheme != "https" && scheme != "http") throw PinnedFailure("NETWORK", "Invalid URL")

    var trustManager: PinningTrustManager? = null
    val pin = request.pin?.takeIf { it.isNotBlank() && scheme == "https" }
    if (pin != null && Pins.digest(pin) == null) throw PinnedFailure("PIN_MISMATCH", "Invalid pin")

    val connection = try {
      url.openConnection() as HttpURLConnection
    } catch (error: IOException) {
      throw PinnedFailure("NETWORK", error.message ?: "Connection failed")
    }
    try {
      if (pin != null && connection is HttpsURLConnection) {
        val manager = PinningTrustManager(pin)
        trustManager = manager
        val context = SSLContext.getInstance("TLS")
        context.init(null, arrayOf(manager), null)
        connection.sslSocketFactory = context.socketFactory
        connection.hostnameVerifier = anyHost
      }
      connection.instanceFollowRedirects = false
      connection.useCaches = false
      connection.connectTimeout = request.timeoutMs
      connection.readTimeout = request.timeoutMs
      connection.requestMethod = request.method.uppercase()
      for ((name, value) in request.headers) {
        if (!name.equals("cookie", ignoreCase = true)) connection.setRequestProperty(name, value)
      }
      val body = request.body
      if (body != null && connection.requestMethod != "GET") {
        connection.doOutput = true
        val bytes = body.toByteArray(Charsets.UTF_8)
        connection.setFixedLengthStreamingMode(bytes.size)
        connection.outputStream.use { it.write(bytes) }
      }
      val status = connection.responseCode
      val headers = HashMap<String, String>()
      for ((name, values) in connection.headerFields) {
        if (name != null) headers[name.lowercase()] = values.joinToString(", ")
      }
      val stream: InputStream? = if (status >= 400) connection.errorStream else try {
        connection.inputStream
      } catch (_: IOException) {
        connection.errorStream
      }
      val text = stream?.use { it.readBytes().toString(Charsets.UTF_8) } ?: ""
      return PinnedResult(status, headers, text)
    } catch (failure: PinnedFailure) {
      throw failure
    } catch (error: SocketTimeoutException) {
      throw PinnedFailure("TIMEOUT", "The request timed out")
    } catch (error: Exception) {
      if (trustManager?.mismatch == true) {
        throw PinnedFailure("PIN_MISMATCH", "The server certificate does not match the pin")
      }
      throw PinnedFailure("NETWORK", error.message ?: "Network error")
    } finally {
      connection.disconnect()
    }
  }
}
