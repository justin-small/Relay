package com.relay.signage

import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.io.RandomAccessFile

/** Decisions with no Android in them, so they are tested on the build computer (`src/test`). */

const val DEFAULT_PORT = 8090

data class Address(val host: String, val port: Int) {
    /** An IPv6 address is written in brackets in a link. */
    val base: String get() = "http://${if (':' in host) "[$host]" else host}:$port"
}

/** An address as someone types or pastes it: a name or IP, perhaps with a scheme, a port or a path. */
fun readAddress(typed: String): Address? {
    val text = typed.trim().substringAfter("://").substringBefore('/').trim()
    val host: String
    val port: String?
    if (text.startsWith("[")) {
        host = text.substringAfter('[').substringBefore(']', "")
        port = text.substringAfter(']', "").takeIf { it.isNotEmpty() }?.let { if (it.startsWith(":")) it.drop(1) else return null }
        if (':' !in host || !host.all { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' }) return null
    } else {
        if (text.count { it == ':' } > 1) return null
        host = text.substringBefore(':')
        port = if (':' in text) text.substringAfter(':') else null
        val named = host.isNotEmpty() && host.length <= 253 && host.split('.').all { label ->
            label.isNotEmpty() && label.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }
        }
        if (!named) return null
    }
    val number = if (port == null) DEFAULT_PORT else port.toIntOrNull() ?: return null
    return if (number in 1..65535) Address(host, number) else null
}

/** What Relay answers a device's hello with. */
sealed interface Hello {
    data class Waiting(val code: String) : Hello
    data class Paired(val name: String, val path: String?) : Hello

    /** Relay answered, but not as signage does: the module is off, or Relay is older than this app. */
    data object NoSignage : Hello

    /** Relay answers only to its own addresses and names, and this was not one of them. */
    data object WrongName : Hello
    data object Busy : Hello
    data object Unreachable : Hello
}

private val screenPath = Regex("/signage/[a-z0-9]([a-z0-9-]{0,46}[a-z0-9])?")

fun isScreenPath(path: String): Boolean = screenPath.matches(path)

fun readHello(status: Int, body: String): Hello {
    if (status == 503) return Hello.Busy
    if (status == 421) return Hello.WrongName
    if (status != 200) return Hello.NoSignage
    val said = runCatching { JSONObject(body) }.getOrNull() ?: return Hello.NoSignage
    return when (said.optString("status")) {
        "waiting" -> said.optString("code").takeIf { it.length in 4..12 }?.let { Hello.Waiting(it) } ?: Hello.NoSignage
        "paired" -> Hello.Paired(said.optString("name"), if (said.isNull("path")) null else said.optString("path").takeIf(::isScreenPath))
        else -> Hello.NoSignage
    }
}

/** A code in two halves, easier to read across a room. */
fun spaced(code: String): String = code.chunked((code.length + 1) / 2).joinToString(" ")

private val mediaName = Regex("[0-9a-f]{64}\\.[a-z0-9]{2,5}")
private val mediaLink = Regex("/signage/_/media/([0-9a-f]{64}\\.[a-z0-9]{2,5})")

fun isMediaName(name: String): Boolean = mediaName.matches(name)

/** The uploaded files a screen's state names, in playing order. */
fun mediaIn(state: String): List<String> = mediaLink.findAll(state.replace("\\/", "/")).map { it.groupValues[1] }.distinct().toList()

/** How far Relay's clock is ahead of this device's, in a state just received; null when it does not say. */
fun clockAhead(state: String, now: Long): Long? =
    runCatching { JSONObject(state).getLong("server_time") - now }.getOrNull()

/**
 * A kept state as Relay would say it now. The player takes its clock from `server_time`, so an old one would stop
 * the date and every countdown at the moment it was kept.
 */
fun stateNow(kept: String, ahead: Long, now: Long): String =
    runCatching { JSONObject(kept).put("server_time", now + ahead).toString() }.getOrDefault(kept)

/** Whether a state says nothing new beside the time, with Relay's clock as far ahead as before (give or take two seconds). */
fun sameState(kept: String, keptAhead: Long?, fresh: String, ahead: Long?): Boolean {
    fun timeless(state: String) = runCatching { JSONObject(state).apply { remove("server_time") }.toString() }.getOrDefault(state)
    val clockKept = if (keptAhead == null || ahead == null) keptAhead == ahead else kotlin.math.abs(keptAhead - ahead) <= 2_000
    return clockKept && timeless(kept) == timeless(fresh)
}

/** The first and last byte a `Range` header asks for, in a file of `size` bytes. */
fun readRange(header: String?, size: Long): LongRange? {
    val asked = header?.trim()?.takeIf { it.startsWith("bytes=") && ',' !in it }?.removePrefix("bytes=") ?: return null
    if ('-' !in asked) return null
    val from = asked.substringBefore('-').trim()
    val to = asked.substringAfter('-').trim()
    val range = if (from.isEmpty()) {
        val last = to.toLongOrNull()?.takeIf { it > 0 } ?: return null
        (size - last).coerceAtLeast(0)..<size
    } else {
        val first = from.toLongOrNull() ?: return null
        val end = if (to.isEmpty()) size - 1 else to.toLongOrNull() ?: return null
        first..end.coerceAtMost(size - 1)
    }
    return range.takeIf { it.first in 0..<size && !it.isEmpty() }
}

/**
 * Part of a file, for a WebView answered from disk.
 *
 * Chromium asks a stream it is given for the whole size (`available`) and skips to the asked-for part itself, whatever
 * the answer's headers say. So this starts at the beginning of the file and jumps to the part either when told to skip
 * there or at the first read, and is right for a WebView that does either.
 */
class PartOfFile(file: File, private val part: LongRange) : InputStream() {
    private val from = RandomAccessFile(file, "r")
    private val size = from.length()
    private var at = 0L
    private var begun = false

    private fun begin() {
        if (begun) return
        begun = true
        at = part.first
        from.seek(at)
    }

    private fun left() = (part.last + 1 - at).coerceAtLeast(0)

    override fun available(): Int = (if (begun) left() else size).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()

    override fun skip(n: Long): Long {
        if (n <= 0) return 0
        if (!begun && n <= part.first) {
            // The WebView seeking to the part by itself, perhaps in several steps.
            at += n
            if (at >= part.first) begin()
            return n
        }
        begin()
        val step = n.coerceAtMost(left())
        at += step
        from.seek(at)
        return step
    }

    override fun read(): Int {
        val one = ByteArray(1)
        return if (read(one, 0, 1) == 1) one[0].toInt() and 0xff else -1
    }

    override fun read(into: ByteArray, off: Int, len: Int): Int {
        begin()
        if (len == 0) return 0
        val want = left().coerceAtMost(len.toLong()).toInt()
        if (want == 0) return -1
        val got = from.read(into, off, want)
        if (got > 0) at += got
        return got
    }

    override fun close() = from.close()
}

data class Kept(val name: String, val size: Long, val used: Long)

/**
 * Which kept files to delete so that `need` more bytes fit: the longest unused first, and never one the screen plays now.
 * Null when even that would not make room.
 */
fun toDelete(kept: List<Kept>, wanted: Set<String>, need: Long, free: Long, keepFree: Long, cap: Long): List<String>? {
    var short = maxOf(need + keepFree - free, kept.sumOf { it.size } + need - cap)
    val out = mutableListOf<String>()
    for (file in kept.filter { it.name !in wanted }.sortedBy { it.used }) {
        if (short <= 0) break
        out += file.name
        short -= file.size
    }
    return out.takeIf { short <= 0 }
}

fun isPin(text: String): Boolean = text.length in 4..8 && text.all { it in '0'..'9' }
