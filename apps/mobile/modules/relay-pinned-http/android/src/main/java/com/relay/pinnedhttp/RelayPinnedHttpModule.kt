package com.relay.pinnedhttp

import android.annotation.SuppressLint
import android.net.Uri
import android.os.Bundle
import android.util.Base64
import java.util.concurrent.ConcurrentHashMap
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.functions.Coroutine
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.records.Field
import expo.modules.kotlin.records.Record
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.URL
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val MAX_BODY = 8 * 1024 * 1024
private const val MAX_FILE = 60 * 1024 * 1024
private const val MAX_UPLOAD = 25L * 1024 * 1024
private const val TIMEOUT_MS = 12_000
/** Given instead of a fingerprint: check the certificate the ordinary way. */
internal const val SYSTEM_TRUST = "system"

class RequestOptions : Record {
  @Field var url: String = ""
  @Field var method: String = "GET"
  @Field var headers: Map<String, String> = emptyMap()
  @Field var body: String? = null
  @Field var fingerprint: String = ""
}

private fun hex(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

/**
 * [pin] is one SHA-256 or several separated by commas: of the certificate, or of its public key, which Relay keeps when it
 * replaces the certificate.
 */
internal fun pinMatches(pin: String, leaf: X509Certificate): Boolean {
  val pins = pin.lowercase().split(",")
  return hex(leaf.encoded) in pins || hex(leaf.publicKey.encoded) in pins
}

/** Trusts the certificate [pin] matches; with no pin it only notes what it sees. */
@SuppressLint("CustomX509TrustManager")
internal class PinTrust(private val pin: String?) : X509TrustManager {
  var seen = ""
  var mismatch = false

  override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) =
    throw CertificateException("Not a server")

  override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
    val leaf = chain?.firstOrNull() ?: throw CertificateException("No certificate")
    seen = hex(leaf.encoded)
    if (pin != null && !pinMatches(pin, leaf)) {
      mismatch = true
      throw CertificateException("Certificate changed")
    }
  }

  override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

private class Answer(val status: Int, val headers: Map<String, String>, val body: ByteArray, val seen: String)

private fun read(stream: InputStream?, limit: Int): ByteArray {
  if (stream == null) return ByteArray(0)
  val out = ByteArrayOutputStream()
  val chunk = ByteArray(16 * 1024)
  stream.use {
    while (true) {
      val n = it.read(chunk)
      if (n < 0) break
      if (out.size() + n > limit) throw CodedException("ERR_TOO_BIG", "Relay sent too much.", null)
      out.write(chunk, 0, n)
    }
  }
  return out.toByteArray()
}

private fun send(options: RequestOptions, pin: String?, limit: Int, file: File? = null): Answer {
  val url = URL(options.url)
  if (url.protocol != "https") throw CodedException("ERR_URL", "That is not an HTTPS address.", null)
  val trust = PinTrust(pin)
  val connection = url.openConnection() as HttpsURLConnection
  try {
    // Relay's outside address has a certificate from a public authority, checked as any other, name and all.
    if (pin != SYSTEM_TRUST) {
      connection.sslSocketFactory = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }.socketFactory
      // The pinned certificate is the identity: Relay is reached by whatever address it has today.
      connection.hostnameVerifier = HostnameVerifier { _, _ -> true }
    }
    connection.instanceFollowRedirects = false
    connection.useCaches = false
    connection.connectTimeout = TIMEOUT_MS
    connection.readTimeout = TIMEOUT_MS
    connection.requestMethod = options.method
    options.headers.forEach { (name, value) -> connection.setRequestProperty(name, value) }
    options.body?.let { body ->
      connection.doOutput = true
      connection.outputStream.use { it.write(body.toByteArray()) }
    }
    file?.let { source ->
      connection.doOutput = true
      connection.setFixedLengthStreamingMode(source.length())
      connection.outputStream.use { out -> source.inputStream().use { it.copyTo(out) } }
    }
    val status = connection.responseCode
    val headers = connection.headerFields.entries
      .filter { it.key != null }
      .associate { it.key.lowercase() to it.value.joinToString(", ") }
    val stream = if (status >= 400) connection.errorStream else connection.inputStream
    return Answer(status, headers, read(stream, limit), trust.seen)
  } catch (error: IOException) {
    if (trust.mismatch) throw CodedException("ERR_CERT_CHANGED", "Relay's certificate has changed.", error)
    throw CodedException("ERR_NETWORK", "Relay could not be reached.", error)
  } finally {
    connection.disconnect()
  }
}

class RelayPinnedHttpModule : Module() {
  private val links = ConcurrentHashMap<Int, PinnedLink>()

  override fun definition() = ModuleDefinition {
    Name("RelayPinnedHttp")

    Events("onLink")

    AsyncFunction("open") { id: Int, options: RequestOptions, socket: Boolean ->
      val link = PinnedLink(options.fingerprint) { event ->
        sendEvent("onLink", Bundle().apply {
          putInt("id", id)
          event.forEach { (key, value) -> if (value is Int) putInt(key, value) else putString(key, value.toString()) }
        })
        if (event["type"] == "close") links.remove(id)
      }
      val secure = options.url.startsWith("wss://") || options.url.startsWith("https://")
      if (!secure || links.size >= 16) {
        sendEvent("onLink", Bundle().apply { putInt("id", id); putString("type", "close"); putInt("code", 1006); putString("reason", "") })
      } else {
        links[id] = link
        if (socket) link.openSocket(options) else link.openStream(options)
      }
    }

    AsyncFunction("send") { id: Int, text: String -> links[id]?.send(text) }

    AsyncFunction("sendBinary") { id: Int, base64: String -> links[id]?.send(Base64.decode(base64, Base64.DEFAULT)) }

    AsyncFunction("close") { id: Int, code: Int, reason: String -> links[id]?.close(code, reason) }

    OnDestroy { links.values.forEach { it.close(1001, "") } }

    AsyncFunction("request") Coroutine { options: RequestOptions ->
      withContext(Dispatchers.IO) {
        val answer = send(options, options.fingerprint, MAX_BODY)
        mapOf("status" to answer.status, "headers" to answer.headers, "body" to String(answer.body))
      }
    }

    AsyncFunction("download") Coroutine { options: RequestOptions, fileName: String ->
      withContext(Dispatchers.IO) {
        val answer = send(options, options.fingerprint, MAX_FILE)
        val context = appContext.reactContext
        if (answer.status != 200 || context == null) {
          throw CodedException("ERR_DOWNLOAD", "Relay did not send that file.", null)
        }
        val folder = File(context.cacheDir, "relay-files").apply { mkdirs() }
        val target = File(folder, File(fileName).name)
        target.writeBytes(answer.body)
        "file://${target.absolutePath}"
      }
    }

    AsyncFunction("upload") Coroutine { options: RequestOptions, fileUri: String ->
      withContext(Dispatchers.IO) {
        val file = File(Uri.parse(fileUri).path ?: "")
        if (!file.isFile || file.length() > MAX_UPLOAD) {
          throw CodedException("ERR_UPLOAD", "That file cannot be sent.", null)
        }
        val answer = send(options, options.fingerprint, MAX_BODY, file)
        mapOf("status" to answer.status, "headers" to answer.headers, "body" to String(answer.body))
      }
    }

    // For pairing by hand: reads the certificate's fingerprint so the person can compare it. Sends nothing.
    AsyncFunction("fingerprint") Coroutine { url: String ->
      withContext(Dispatchers.IO) {
        val options = RequestOptions()
        options.url = url
        options.method = "HEAD"
        send(options, null, MAX_BODY).seen
      }
    }
  }
}
