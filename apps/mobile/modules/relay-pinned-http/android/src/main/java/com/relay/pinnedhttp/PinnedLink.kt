package com.relay.pinnedhttp

import android.util.Base64
import java.io.IOException
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString

private const val MAX_MESSAGE = 1024 * 1024

/** A connection that stays open: a WebSocket, or an event stream read as it arrives. Trusts only the pinned certificate. */
class PinnedLink(private val pin: String, private val emit: (Map<String, Any>) -> Unit) {
  private var socket: WebSocket? = null
  private var call: Call? = null
  @Volatile private var done = false

  private fun client(): OkHttpClient {
    val builder = OkHttpClient.Builder()
      .followRedirects(false)
      .connectTimeout(12, TimeUnit.SECONDS)
      // Both kinds speak at least every half minute, so longer than this is a dead line.
      .readTimeout(60, TimeUnit.SECONDS)
      // An upgraded socket has no read timeout: a ping with no answer is what ends a dead one.
      .pingInterval(20, TimeUnit.SECONDS)
    if (pin != SYSTEM_TRUST) {
      val trust = PinTrust(pin)
      val tls = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }
      // The pinned certificate is the identity: Relay is reached by whatever address it has today.
      builder.sslSocketFactory(tls.socketFactory, trust).hostnameVerifier { _, _ -> true }
    }
    return builder.build()
  }

  private fun builder(options: RequestOptions): Request.Builder {
    val request = Request.Builder().url(options.url)
    options.headers.forEach { (name, value) -> request.header(name, value) }
    return request
  }

  fun openSocket(options: RequestOptions) {
    socket = client().newWebSocket(builder(options).build(), object : WebSocketListener() {
      override fun onOpen(webSocket: WebSocket, response: Response) = emit(mapOf("type" to "open"))

      override fun onMessage(webSocket: WebSocket, text: String) {
        if (text.length > MAX_MESSAGE) return close(1009, "too big")
        emit(mapOf("type" to "text", "data" to text))
      }

      override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
        if (bytes.size > MAX_MESSAGE) return close(1009, "too big")
        emit(mapOf("type" to "binary", "data" to Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP)))
      }

      override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
        webSocket.close(1000, null)
        end(code, reason)
      }

      override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = end(1006, "")
    })
  }

  fun openStream(options: RequestOptions) {
    val next = client().newCall(builder(options).build())
    call = next
    next.enqueue(object : Callback {
      override fun onFailure(call: Call, e: IOException) = end(1006, "")

      override fun onResponse(call: Call, response: Response) {
        response.use {
          if (it.code != 200) return end(it.code, "refused")
          emit(mapOf("type" to "open"))
          val source = it.body?.source() ?: return end(1006, "")
          val chunk = ByteArray(16 * 1024)
          try {
            while (true) {
              val n = source.read(chunk)
              if (n < 0) break
              val data = chunk.toByteString(0, n).toByteArray()
              emit(mapOf("type" to "binary", "data" to Base64.encodeToString(data, Base64.NO_WRAP)))
            }
          } catch (_: IOException) {
            // The line dropped or was closed: said below.
          }
          end(1006, "")
        }
      }
    })
  }

  fun send(text: String) {
    socket?.send(text)
  }

  fun send(bytes: ByteArray) {
    socket?.send(bytes.toByteString())
  }

  fun close(code: Int, reason: String) {
    // Only 1000 and 3000-4999 may be sent by an application.
    socket?.close(if (code == 1000 || code in 3000..4999) code else 1000, reason)
    end(code, reason)
    call?.cancel()
  }

  /** Says the connection ended, once. */
  @Synchronized
  private fun end(code: Int, reason: String) {
    if (done) return
    done = true
    emit(mapOf("type" to "close", "code" to code, "reason" to reason))
  }
}
