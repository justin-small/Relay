package com.relay.signage

import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

class Reply(val status: Int, val type: String, val policy: String?, val body: ByteArray) {
    val text: String get() = body.toString(Charsets.UTF_8)
}

/** Short requests to Relay on the local network. Every call blocks and throws [IOException] when Relay is out of reach. */
object Http {
    const val TEXT_MAX = 4 * 1024 * 1024

    private fun open(url: String): HttpURLConnection = (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = 4_000
        readTimeout = 8_000
        instanceFollowRedirects = false
        useCaches = false
    }

    private fun <T> HttpURLConnection.use(work: (HttpURLConnection) -> T): T = try {
        work(this)
    } finally {
        disconnect()
    }

    /** All of `from`, unless it is longer than `max` bytes. */
    fun upTo(from: InputStream, max: Int): ByteArray {
        val out = ByteArrayOutputStream()
        val block = ByteArray(16 * 1024)
        while (true) {
            val n = from.read(block)
            if (n < 0) return out.toByteArray()
            if (out.size() + n > max) throw IOException("the answer is too long")
            out.write(block, 0, n)
        }
    }

    private fun reply(from: HttpURLConnection): Reply {
        val status = from.responseCode
        val body = (if (status >= 400) from.errorStream else from.inputStream)?.use { upTo(it, TEXT_MAX) } ?: ByteArray(0)
        return Reply(status, from.contentType.orEmpty(), from.getHeaderField("Content-Security-Policy"), body)
    }

    fun get(url: String): Reply = open(url).use(::reply)

    fun post(url: String, json: JSONObject): Reply = send(url, json.toString().toByteArray(), mapOf("Content-Type" to "application/json"))

    fun send(url: String, body: ByteArray, headers: Map<String, String>): Reply = open(url).use {
        it.requestMethod = "POST"
        it.doOutput = true
        for ((name, value) in headers) it.setRequestProperty(name, value)
        it.outputStream.use { out -> out.write(body) }
        reply(it)
    }

    /**
     * Download to `into` through a file beside it, asking `room` first with the size. The name's first 64 characters are the
     * SHA-256 of the content, so a download that was cut short or changed on the way is thrown away.
     */
    fun download(url: String, into: File, room: (Long) -> Boolean): Boolean = open(url).use {
        if (it.responseCode != 200) return@use false
        val size = it.contentLengthLong
        if (size < 0 || !room(size)) return@use false
        val part = File(into.path + ".part")
        try {
            val digest = MessageDigest.getInstance("SHA-256")
            part.outputStream().use { out ->
                it.inputStream.use { from ->
                    val block = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        val n = from.read(block)
                        if (n < 0) break
                        total += n
                        if (total > size) return@use
                        digest.update(block, 0, n)
                        out.write(block, 0, n)
                    }
                }
            }
            val sha = digest.digest().joinToString("") { b -> "%02x".format(b) }
            sha == into.name.take(64) && part.renameTo(into)
        } finally {
            part.delete()
        }
    }
}
