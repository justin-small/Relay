package com.relay.signage

import android.annotation.SuppressLint
import org.json.JSONObject
import java.io.IOException
import java.net.URL
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.Certificate
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.X509TrustManager

/**
 * Parent paging's own connection. Children's names travel on it, so it is encrypted and goes to one computer only: the one whose
 * certificate made the code that someone compared in Relay before pairing this display. Every call blocks.
 */
class PagingLink(kept: Kept?, private val save: (Kept) -> Unit) {
    /** `key` is this display's secret for parent paging. Relay is told it, and knows the display by it. */
    data class Kept(val key: String, val certificate: String? = null, val publicKey: String? = null, val paired: Boolean = false)

    sealed interface Answer {
        data class Answered(val status: Int, val said: Json) : Answer
        data object Unreachable : Answer

        /** Someone else's certificate. Nothing was sent. */
        data object Changed : Answer
    }

    private var held = kept ?: Kept(randomHex()).also(save)

    @Synchronized
    private fun change(with: (Kept) -> Kept) {
        val now = with(held)
        if (now == held) return
        held = now
        save(now)
    }

    @Synchronized
    private fun now() = held

    /** The code to compare, once Relay's certificate has been seen. */
    val code: String
        get() {
            val now = now()
            return now.certificate?.let { pairingCode(sha256(pairingWords(it, now.key).toByteArray())) }.orEmpty()
        }

    /** Start over: a new secret, with whichever certificate is there now. */
    fun forget() = change { Kept(randomHex()) }

    fun paired() = change { it.copy(paired = true) }

    fun post(host: String, port: Int, path: String, body: JSONObject): Answer {
        val first = send(host, port, path, body)
        // Before pairing, another certificate is only a new code to compare, with a secret the first one never heard.
        if (first != Answer.Changed || now().paired) return first
        forget()
        return send(host, port, path, body)
    }

    private fun send(host: String, port: Int, path: String, body: JSONObject): Answer {
        val pin = Pin()
        val to = URL(Address(host, port).base.replaceFirst("http:", "https:") + path).openConnection() as HttpsURLConnection
        return try {
            to.sslSocketFactory = SSLContext.getInstance("TLS").apply { init(null, arrayOf(pin), null) }.socketFactory
            // Relay's certificate names no address: which computer it is, the certificate itself says.
            to.setHostnameVerifier { _, session ->
                try {
                    session.peerCertificates.firstOrNull()?.let { sha256(it.encoded) } == now().certificate
                } catch (_: SSLPeerUnverifiedException) {
                    false
                }
            }
            to.connectTimeout = 4_000
            to.readTimeout = 8_000
            to.instanceFollowRedirects = false
            to.useCaches = false
            to.requestMethod = "POST"
            to.doOutput = true
            to.setRequestProperty("Content-Type", "application/json")
            to.outputStream.use { it.write(JSONObject(body.toString()).put("key", now().key).toString().toByteArray()) }
            val status = to.responseCode
            val said = (if (status >= 400) to.errorStream else to.inputStream)?.use { Http.upTo(it, Http.TEXT_MAX) } ?: ByteArray(0)
            Answer.Answered(status, Json.read(said.toString(Charsets.UTF_8)))
        } catch (_: IOException) {
            if (pin.refused) Answer.Changed else Answer.Unreachable
        } finally {
            to.disconnect()
        }
    }

    /** Lets through one certificate and refuses every other, whoever signed it. */
    @SuppressLint("CustomX509TrustManager") // stricter than the system's own, which cannot know a church's certificate
    private inner class Pin : X509TrustManager {
        @Volatile
        var refused = false

        override fun checkServerTrusted(chain: Array<out X509Certificate>?, type: String?) {
            val leaf: Certificate = chain?.firstOrNull() ?: throw CertificateException("no certificate")
            val certificate = sha256(leaf.encoded)
            val publicKey = sha256(leaf.publicKey.encoded)
            val before = now()
            if (before.certificate == certificate) return
            // Relay renews its certificate every year with the same key; another key is another computer.
            if (before.certificate != null && !(before.paired && before.publicKey == publicKey)) {
                refused = true
                throw CertificateException("not the certificate this display was paired with")
            }
            change { it.copy(certificate = certificate, publicKey = publicKey) }
        }

        override fun checkClientTrusted(chain: Array<out X509Certificate>?, type: String?) = throw CertificateException("this app serves nobody")

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }
}

private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(java.util.Locale.ROOT, it) }

fun sha256(bytes: ByteArray): String = hex(MessageDigest.getInstance("SHA-256").digest(bytes))

/** 128 bits nobody can guess. */
fun randomHex(): String = hex(ByteArray(16).also { SecureRandom().nextBytes(it) })
