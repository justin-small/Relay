package com.relay.signage

import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.ExecutorService
import java.util.concurrent.RejectedExecutionException
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.sin

// How a live display's messages come over the network, and how its feeds share the screen. The parts that decide are plain,
// tested on their own; `Flow` is the one with a connection in it.

/** Relay's event stream: a `data:` line for each message, and an `id:` line before some. */
class EventReader {
    private val line = ByteArrayOutputStream()
    private var tooLong = false

    /** Where to carry on from after a break. */
    var last: String? = null
        private set

    fun read(data: ByteArray, length: Int = data.size): List<Json> {
        val out = mutableListOf<Json>()
        var from = 0
        for (at in 0..<length) {
            if (data[at] != '\n'.code.toByte()) continue
            line.write(data, from, at - from)
            from = at + 1
            if (!tooLong) take(line.toByteArray().toString(Charsets.UTF_8), out)
            tooLong = false
            line.reset()
        }
        line.write(data, from, length - from)
        if (line.size() > MOST) {
            tooLong = true
            line.reset()
        }
        return out
    }

    private fun take(text: String, out: MutableList<Json>) {
        if (text.startsWith("data:")) Json.read(text.drop(5)).takeIf { it.exists }?.let(out::add) else if (text.startsWith("id:")) last = text.drop(3).trim()
    }

    private companion object {
        const val MOST = 4 * 1024 * 1024
    }
}

/** The pictures of a camera, sent one after another as the parts of one endless answer. */
class PictureReader {
    private val head = ByteArrayOutputStream()
    private var ending = 0
    private var picture: ByteArray? = null
    private var filled = 0

    fun read(data: ByteArray, length: Int = data.size): List<ByteArray> {
        val out = mutableListOf<ByteArray>()
        var at = 0
        while (at < length) {
            val into = picture
            if (into == null) {
                head(data[at++])
            } else {
                val part = min(into.size - filled, length - at)
                data.copyInto(into, filled, at, at + part)
                filled += part
                at += part
            }
            val now = picture
            if (now != null && filled == now.size) {
                out += now
                picture = null
            }
        }
        return out
    }

    private fun head(byte: Byte) {
        head.write(byte.toInt())
        ending = if (byte == END[ending]) ending + 1 else if (byte == END[0]) 1 else 0
        if (ending == END.size) {
            val length = head.toByteArray().toString(Charsets.ISO_8859_1).lines().firstOrNull { it.startsWith("content-length:", ignoreCase = true) }?.drop(15)?.trim()?.toIntOrNull()
            if (length != null && length in 0..MOST) {
                picture = ByteArray(length)
                filled = 0
            }
        } else if (head.size() <= HEAD_MOST) {
            return
        }
        ending = 0
        head.reset()
    }

    private companion object {
        const val MOST = 32 * 1024 * 1024
        const val HEAD_MOST = 64 * 1024
        val END = "\r\n\r\n".toByteArray()
    }
}

/**
 * How many columns `count` feeds take in a space, and how tall each row is. Rows that would be too low to read are given their
 * room and the whole scrolls.
 */
fun arrange(count: Int, width: Double, height: Double, leastWidth: Double, leastHeight: Double): Pair<Int, Double> {
    if (count <= 1 || width <= 0 || height <= 0) return 1 to height.coerceAtLeast(0.0)
    var best = 1 to 0.0
    var largest = 0.0
    for (columns in 1..count) {
        val across = width / columns
        if (columns > 1 && across < leastWidth) break
        val row = height / ((count + columns - 1) / columns)
        // The size of a 16:9 picture in it. Nearly as large either way: side by side, which leaves lists their height.
        val size = min(across, row * 16 / 9)
        if (size >= largest * 0.8) best = columns to row
        largest = maxOf(largest, size)
    }
    return best.first to best.second.coerceAtLeast(leastHeight)
}

/** What this display tells Relay about itself every half minute. */
fun checkIn(id: String, name: String, version: String, feeds: List<Feed>, rev: Int, uptime: Double, idle: Double): JSONObject =
    JSONObject().put("id", id).put("name", name.take(40)).put("version", version.take(32)).put("board", "signage-app").put("panes", REPORTED_FEEDS)
        .put("scripts", JSONArray()).put("feeds", JSONArray(feeds.take(REPORTED_FEEDS).map { it.raw.raw })).put("feed_rev", rev)
        .put("uptime_s", uptime.toLong()).put("idle_s", idle.toLong())

enum class Tune(private vararg val notes: Int) {
    PAGE(660, 880), ATTENTION(880, 880), URGENT(1320, 1320, 1320);

    /** The notes as sound at [RATE]. Each swells and fades, so it does not click. */
    val pcm: ShortArray
        get() {
            val out = ShortArray(notes.size * (NOTE + GAP))
            notes.forEachIndexed { n, hz ->
                for (i in 0..<NOTE) out[n * (NOTE + GAP) + i] = (sin(2 * PI * hz * i / RATE) * sin(PI * i / NOTE) * 20_000).toInt().toShort()
            }
            return out
        }

    companion object {
        const val RATE = 24_000
        private const val NOTE = RATE * 16 / 100
        private const val GAP = RATE * 6 / 100

        fun of(level: Notice.Level) = when (level) {
            Notice.Level.INFO -> null
            Notice.Level.ATTENTION -> ATTENTION
            Notice.Level.URGENT -> URGENT
        }
    }
}

/**
 * An answer that goes on for as long as both sides like. It ends when Relay goes away, says nothing for `silence` milliseconds, or
 * [stop] is called. Everything it calls is called on its own thread, and nothing is after [stop] returns to that thread.
 */
class Flow(
    private val pool: ExecutorService,
    private val url: String,
    private val silence: Int,
    private val status: (Int) -> Unit,
    private val read: (ByteArray, Int) -> Unit,
    private val ended: () -> Unit,
) {
    @Volatile
    private var stopped = false

    @Volatile
    private var connection: HttpURLConnection? = null

    fun start() = pool.execute {
        try {
            follow()
        } catch (_: IOException) {
            // Gone, or stopped: the same to whoever follows it.
        }
        connection?.disconnect()
        if (!stopped) ended()
    }

    private fun follow() {
        val to = URL(url).openConnection() as HttpURLConnection
        connection = to
        to.connectTimeout = 6_000
        to.readTimeout = silence
        to.instanceFollowRedirects = false
        to.useCaches = false
        to.setRequestProperty("Accept-Encoding", "identity")
        if (stopped) return
        val said = to.responseCode
        if (stopped) return
        status(said)
        if (said != 200) return
        val block = ByteArray(32 * 1024)
        to.inputStream.use { from ->
            while (!stopped) {
                val n = from.read(block)
                if (n < 0) return
                if (!stopped) read(block, n)
            }
        }
    }

    fun stop() {
        stopped = true
        val open = connection ?: return
        // It is waiting for Relay's next word: closing the connection is what wakes it.
        try {
            pool.execute { open.disconnect() }
        } catch (_: RejectedExecutionException) {
            // The app is closing and takes its connections with it.
        }
    }
}
