package com.relay.signage

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.roundToInt
import kotlin.math.truncate

// What a live display shows, as plain data: the feeds there are, how each one's messages are read, and what it says at a
// moment. No screen or network in here, so it is tested on its own. The Apple app makes the same decisions in `Feeds.swift`.

/** A value out of a JSON message. Anything missing or of another kind reads as null, empty or `Json(null)`. */
class Json(value: Any?) {
    val raw: Any? = value.takeUnless { it == JSONObject.NULL }

    operator fun get(key: String) = Json((raw as? JSONObject)?.opt(key))

    val exists get() = raw != null
    val string get() = raw as? String
    val text get() = string.orEmpty()

    /** A text, or a number as text: ids are written both ways. */
    val id get() = string ?: number?.let(::plain).orEmpty()
    val number get() = (raw as? Number)?.toDouble()
    val int get() = number?.toInt()
    val bool get() = raw as? Boolean
    val isTrue get() = bool == true
    val list get() = (raw as? JSONArray)?.let { a -> List(a.length()) { Json(a.opt(it)) } }.orEmpty()

    /** By name, in order. */
    val fields get() = (raw as? JSONObject)?.let { o -> o.keys().asSequence().toList().sorted().map { it to Json(o.opt(it)) } }.orEmpty()

    fun with(key: String, value: Json): Json {
        val out = JSONObject()
        for ((name, held) in fields) out.put(name, held.raw)
        return Json(out.put(key, value.raw))
    }

    /** The same text for the same value, whatever order its fields came in. */
    private val canon: String by lazy {
        when (raw) {
            is JSONObject -> fields.joinToString(",", "{", "}") { (name, held) -> JSONObject.quote(name) + ":" + held.canon }
            is JSONArray -> list.joinToString(",", "[", "]") { it.canon }
            is String -> JSONObject.quote(raw)
            is Number -> plain(raw.toDouble())
            else -> raw.toString()
        }
    }

    override fun equals(other: Any?) = other is Json && (raw === other.raw || canon == other.canon)
    override fun hashCode() = canon.hashCode()
    override fun toString() = canon

    companion object {
        fun read(text: String) = Json(runCatching { JSONTokener(text).nextValue() }.getOrNull().takeIf { it is JSONObject || it is JSONArray })

        private fun plain(n: Double) = if (n == floor(n) && abs(n) < 1e15) n.toLong().toString() else n.toString()
    }
}

// ---------------------------------------------------------------- feeds

/**
 * One thing to show, as Relay's Panels page writes it. `raw` is kept as it came, with fields this app does not read, because
 * Relay compares what a display reports with what it was sent.
 */
data class Feed(val raw: Json) {
    constructor(stream: String, vararg more: Pair<String, Any>) :
        this(Json(JSONObject().put("stream", stream).apply { more.forEach { (name, value) -> put(name, value) } }))

    val stream get() = raw["stream"].text

    /** The same feed wherever it sits in a panel's layout. A sound desk is one feed here, not one for each page. */
    val id: String by lazy {
        listOf(stream, raw["lang"].id, raw["service_type"].id, raw["desk"].id, raw["lane"].id, raw["page"].text, raw["camera"].id, raw["screen"].id, raw["video"].id)
            .joinToString("|")
    }

    /** What to follow on Relay's `/stream`, or null for a feed that is not read from there. */
    val query: String?
        get() = when (stream) {
            "transcription" -> "stream=transcription"
            "translation" -> "stream=translation&lang=${safe(raw["lang"].id)}"
            "service" -> "stream=service&type=${safe(raw["service_type"].id)}"
            "alert", "stage", "clock" -> "stream=$stream"
            "lyrics" -> "stream=lyrics&for=panel"
            "timers" -> "stream=pptimers&for=panel"
            "status" -> "stream=status&desk=1"
            "sound" -> "stream=status&sound=1"
            "mics" -> "stream=desk&view=mics&whole=1"
            "wall" -> "stream=desk&view=wall&desk=${safe(raw["desk"].id)}&page=1&whole=1"
            "buttons" -> if (raw["page"].exists) "stream=buttons&page=${safe(raw["page"].id)}" else "stream=buttons"
            "tally" -> "stream=tally&camera=${safe(raw["camera"].id)}"
            "signage" -> "stream=signage&screen=${safe(raw["screen"].id)}"
            else -> null
        }

    companion object {
        val transcription = Feed("transcription")
    }
}

/** For a link's path or query: everything but plain letters and digits is written as its bytes. */
fun safe(text: String): String = text.toByteArray().joinToString("") {
    val c = it.toInt().toChar()
    if (c in 'a'..'z' || c in 'A'..'Z' || c in '0'..'9' || c == '-' || c == '_') "$c" else "%%%02X".format(Locale.ROOT, it)
}

fun readFeeds(list: Json): List<Feed> = list.list.filter { it["stream"].text.isNotEmpty() }.map(::Feed).distinctBy { it.id }

/** The most feeds Relay keeps for one display; the check-in reports the first of them. */
const val REPORTED_FEEDS = 4

/** What Relay lets this display do, from its last check-in. */
data class Allowed(val showsService: Boolean = false, val controlKey: String? = null, val buttonKey: String? = null, val talkKey: String? = null) {
    constructor(service: Json) : this(
        showsService = service["mode"].text in setOf("show", "control", "both"),
        controlKey = service["key"].string.takeIf { service["mode"].text in setOf("control", "both") },
        buttonKey = service["button_key"].string,
        talkKey = service["talk_key"].string,
    )
}

data class Choices(val title: String, val feeds: List<Feed>)

/** Everything this Relay has to show, in groups. `offers` is its `/api/targets`. */
fun choices(offers: Json, allowed: Allowed, canTalk: Boolean): List<Choices> {
    val pro = offers["propresenter"]
    val desks = offers["desks"].list
    val status = offers["status"].isTrue
    return listOf(
        Choices("Captions", listOf(Feed.transcription) + offers["live"].list.map { Feed("translation", "lang" to it["target"].text) }),
        Choices("Service", buildList {
            if (allowed.showsService) addAll(offers["service"].list.map { Feed("service", "service_type" to it["service_type"].id) })
            if (pro["lyrics"].isTrue) add(Feed("lyrics"))
            if (pro["timers"].isTrue) add(Feed("timers"))
            if (offers["stage"].isTrue) add(Feed("stage"))
            if (offers["clock"].isTrue) add(Feed("clock"))
        }),
        Choices("Screens and video", offers["signage"].list.mapNotNull { row -> row["screen"].int?.let { Feed("signage", "screen" to it) } } +
            offers["video"].list.mapNotNull { row -> row["video"].int?.let { Feed("video", "video" to it) } }),
        Choices("Sound", buildList {
            if (status) add(Feed("sound"))
            if (desks.isNotEmpty()) add(Feed("mics"))
            addAll(desks.mapNotNull { desk -> deskRef(desk)?.let { Feed("wall", "desk" to it, "page" to 1) } })
        }),
        Choices("Team", buildList {
            add(Feed("alert"))
            if (status) add(Feed("status"))
            if (offers["buttons"].isTrue) add(Feed("buttons"))
            addAll(offers["button_pages"].list.map { Feed("buttons", "page" to it["page"].text) })
            addAll(offers["tally"].list.mapNotNull { row -> row["n"].int?.let { Feed("tally", "camera" to it) } })
            if (offers["paging"].exists) add(Feed("paging"))
            if (canTalk) addAll(offers["talk"].list.mapNotNull { lane -> laneOf(lane)?.let { Feed("talk", "lane" to it) } })
        }),
    ).filter { it.feeds.isNotEmpty() }
}

private fun deskRef(desk: Json) = desk["ref"].string ?: desk["desk"].string ?: desk["id"].string
private fun laneOf(lane: Json) = lane["lane"].string ?: lane["id"].string

/** "CHINESE_SIMPLIFIED" as someone would write it. */
fun languageWords(code: String) = code.split('_').filter { it.isNotEmpty() }.joinToString(" ") { it.lowercase(Locale.ROOT).replaceFirstChar(Char::uppercaseChar) }

fun title(feed: Feed, offers: Json): String {
    fun named(list: String, has: (Json) -> Boolean) = offers[list].list.firstOrNull(has)?.let { it["name"].string ?: it["label"].text }?.ifEmpty { null }
    val raw = feed.raw
    return when (feed.stream) {
        "transcription" -> offers["source"]["label"].string ?: "Transcription"
        "translation" -> named("live") { it["target"].text == raw["lang"].text } ?: languageWords(raw["lang"].text)
        "service" -> named("service") { it["service_type"].id == raw["service_type"].id } ?: "Service"
        "alert" -> "Alerts"
        "lyrics" -> "Lyrics"
        "timers" -> "ProPresenter timers"
        "status" -> "Status"
        "clock" -> "Clock"
        "stage" -> "Stage timer"
        "sound" -> "Sound level"
        "mics" -> "Microphones"
        "wall" -> named("desks") { deskRef(it) == raw["desk"].string } ?: "Sound desk"
        "buttons" -> named("button_pages") { raw["page"].exists && it["page"].text == raw["page"].text } ?: "Buttons"
        "tally" -> named("tally") { it["n"].id == raw["camera"].id } ?: "Camera ${raw["camera"].id}"
        "signage" -> named("signage") { it["screen"].id == raw["screen"].id } ?: "Signage"
        "video" -> named("video") { it["video"].id == raw["video"].id } ?: "Video"
        "paging" -> "Parent paging"
        "talk" -> if (raw["lane"].text == "intercom") "Intercom" else named("talk") { laneOf(it) == raw["lane"].string } ?: "Talkback"
        else -> "Unknown feed"
    }
}

/** What a caption feed follows now, and why: a language that is not live is replaced by the transcription until it is. */
fun resolved(feed: Feed, offers: Json): Pair<Feed, String> {
    if (feed.stream != "translation" || !offers["live"].exists || offers["live"].list.any { it["target"].text == feed.raw["lang"].text }) return feed to ""
    return Feed.transcription to "${languageWords(feed.raw["lang"].text)} is not live"
}

fun isRightToLeft(feed: Feed, offers: Json): Boolean {
    val row = if (feed.stream == "translation") offers["live"].list.firstOrNull { it["target"].text == feed.raw["lang"].text } else offers["source"]
    val language = row?.get("iso")?.text.orEmpty().lowercase(Locale.ROOT).takeWhile { it != '-' && it != '_' }
    return language in setOf("ar", "he", "iw", "fa", "ur", "ps", "sd", "ug", "yi", "dv", "ckb")
}

// ---------------------------------------------------------------- captions

/** `open` is the words of the line still being said. */
data class Captions(val lines: List<Line> = emptyList(), val open: String = "") {
    data class Line(val seq: Int, val text: String)

    fun read(message: Json): Captions {
        val seq = message["seq"].int
        if (message["type"].text == "snapshot") {
            return Captions(message["lines"].list.takeLast(KEEP).mapNotNull { line -> line["seq"].int?.let { Line(it, line["text"].text) } }, message["open"].text)
        }
        if (message["type"].exists || seq == null) return this
        if (!message["final"].isTrue) return copy(open = message["text"].string ?: (open + message["delta"].text))
        val text = message["text"].text
        return if (text.isEmpty()) copy(open = "") else Captions((lines.filter { it.seq != seq } + Line(seq, text)).takeLast(KEEP))
    }

    private companion object {
        const val KEEP = 500
    }
}

// ---------------------------------------------------------------- what a feed has said

/**
 * Everything heard on one feed. Times are this device's own seconds since it started: its clock may be wrong, so a message is
 * counted on from the moment it was heard.
 */
class Heard(var link: Link = Link.CONNECTING) {
    enum class Link { CONNECTING, OPEN, LOST, REFUSED }

    var captions = Captions()
        private set
    var message = Json(null)
        private set
    private var at = 0.0

    /** Relay restarted, which clears the stage timer, and nobody has set one since. */
    var cleared = false
        private set

    /** When the link was last open. */
    var seen = 0.0

    fun read(said: Json, now: Double) {
        link = Link.OPEN
        seen = now
        when (said["type"].text) {
            "targets" -> return
            // Only proof that Planning Center still answers.
            "service_tick" -> message = message.with("updated_at", said["updated_at"])
            else -> {
                if (said["type"].text == "stage") {
                    val restarted = message.exists && message["run"] != said["run"] && (!isUnset(message) || message["message"].exists)
                    cleared = isUnset(said) && (cleared || restarted)
                }
                captions = captions.read(said)
                message = said
                at = now
            }
        }
    }

    /** A stage timer nobody has set. */
    private fun isUnset(m: Json) = !m["running"].isTrue && m["kind"].text != "up" && (m["held"].number ?: 0.0) == 0.0 &&
        (m["total"].number ?: 0.0) == 0.0 && m["label"].text.isEmpty()

    /** Seconds since the message. */
    fun since(now: Double) = (now - at).coerceAtLeast(0.0)
}

// ---------------------------------------------------------------- what it looks like

enum class Tone { PLAIN, QUIET, GOOD, WARN, BAD, INFO }

/** Something a press does. */
sealed interface Act {
    data class Button(val page: String?, val id: String) : Act
    data class Alert(val id: String) : Act
    data class Service(val action: String, val ask: String?) : Act
    data class Page(val kid: String) : Act
    data class Arrived(val page: String) : Act
    data object PairAgain : Act
    data object NextMeter : Act
}

/** `fill` is the colour someone gave it, as 0xRRGGBB. `more` is shown when the row is opened. */
data class Cell(
    val id: String, val title: String, val sub: String = "", val value: String = "", val tone: Tone = Tone.PLAIN,
    val fill: Int? = null, val lit: Boolean = false, val more: String = "", val act: Act? = null,
)

sealed interface Part {
    /** As wide as there is room for: a clock, a countdown, a tally. */
    data class Big(val text: String, val tone: Tone) : Part

    /** Large and wrapped: lyrics, a message. */
    data class Words(val text: String, val tone: Tone) : Part
    data class Text(val text: String, val tone: Tone) : Part
    data class Rows(val cells: List<Cell>) : Part
    data class Tiles(val cells: List<Cell>) : Part

    /** Bars from 0 to 1. */
    data class Bars(val bars: List<Double>) : Part
}

data class Face(
    val title: String,
    val note: String = "",
    val noteTone: Tone = Tone.WARN,
    val parts: List<Part> = emptyList(),
    val captions: Captions? = null,
    val rightToLeft: Boolean = false,
    /** The whole of it in one colour: a camera's tally. */
    val flood: Tone? = null,
    /** Buttons that stay in sight below the rest. */
    val actions: List<Cell> = emptyList(),
    /** The row to keep in sight. */
    val current: String? = null,
)

private fun saying(title: String, words: String) = Face(title, parts = listOf(Part.Text(words, Tone.QUIET)))

/** What a face needs beside its feed's own messages. `said` is how each feed's last press went, `meter` which sound meter is shown. */
data class Around(
    val offers: Json = Json(null), val allowed: Allowed = Allowed(), val paging: Paging = Paging(),
    val said: Map<String, String> = emptyMap(), val meter: Int = 0, val hour24: Boolean = false,
)

/** 65 is "1:05", 3725 is "1:02:05" and -5 is "-0:05". */
fun span(seconds: Double): String {
    val s = floor(abs(seconds)).coerceIn(0.0, 359_999.0).toInt()
    val text = if (s >= 3600) "%d:%02d:%02d".format(Locale.ROOT, s / 3600, s / 60 % 60, s % 60) else "%d:%02d".format(Locale.ROOT, s / 60, s % 60)
    return if (seconds <= -1) "-$text" else text
}

/** A countdown says 0:01 until it is over; a count up says 0:00 for its first second. */
fun wholeSeconds(seconds: Double, down: Boolean) = if (down && seconds > 0) ceil(seconds) else truncate(seconds)

/** The time of day at `epoch` in a zone `offset` seconds ahead of UTC. */
fun timeOfDay(epoch: Double, offset: Double, hour24: Boolean): String {
    if (!epoch.isFinite() || !offset.isFinite() || abs(epoch) >= 1e12 || abs(offset) >= 1e6) return ""
    val day = Math.floorMod(floor(epoch + offset).toLong(), 86_400L).toInt()
    val (h, m, s) = listOf(day / 3600, day / 60 % 60, day % 60)
    return if (hour24) "%02d:%02d:%02d".format(Locale.ROOT, h, m, s) else "%d:%02d:%02d %s".format(Locale.ROOT, (h + 11) % 12 + 1, m, s, if (h < 12) "AM" else "PM")
}

private val colours = mapOf(
    "red" to 0xD64545, "green" to 0x3FA34D, "yellow" to 0xD9B52F, "blue" to 0x3D6FD6, "purple" to 0x8E5BC2,
    "cyan" to 0x2FB4C2, "white" to 0xD0D0D0, "orange" to 0xD9802F, "pink" to 0xD65B9A,
)

fun colour(word: String): Int? = colours[word.lowercase(Locale.ROOT)] ?: word.takeIf { it.startsWith("#") && it.length == 7 }?.drop(1)?.toIntOrNull(16)?.takeIf { it >= 0 }

private fun joined(vararg parts: String) = parts.filter { it.isNotEmpty() }.joinToString(" · ")

private const val AWAY = "Relay is offline or this device is not connected"

/** How long a feed's last message is still the truth once Relay is out of reach. Captions, lyrics and lists stay up. */
private val staleAfter = mapOf("status" to 20, "sound" to 20, "tally" to 16, "timers" to 40, "mics" to 20, "wall" to 20, "clock" to 600, "stage" to 600)

/** What a feed says at `now`. */
fun face(feed: Feed, heard: Heard, around: Around, now: Double): Face {
    val name = title(feed, around.offers)
    if (feed.stream == "paging") return pagingFace(name, around)
    if (feed.query == null) return saying(name, "This app cannot show this feed. Update the app.")
    if (heard.link == Heard.Link.REFUSED) return saying(name, refusedWords(feed.stream))
    val lost = heard.link == Heard.Link.LOST
    val m = heard.message
    if (!m.exists) return saying(name, if (lost) AWAY else "Connecting to Relay")
    val limit = staleAfter[feed.stream]
    if (lost && limit != null && now - heard.seen > limit) {
        return if (feed.stream == "tally") Face(name, parts = listOf(Part.Big("NO TALLY", Tone.PLAIN)), flood = Tone.QUIET) else saying(name, AWAY)
    }
    val out = when (feed.stream) {
        "transcription", "translation" -> resolved(feed, around.offers).let { (shown, note) ->
            Face(name, note, captions = heard.captions, rightToLeft = isRightToLeft(shown, around.offers))
        }
        "service" -> serviceFace(name, heard, around, now)
        "alert" -> alertFace(name, m)
        "lyrics" -> lyricsFace(name, m)
        "timers" -> timersFace(name, heard, now)
        "status" -> statusFace(name, heard, now)
        "clock" -> clockFace(name, heard, around, now)
        "stage" -> stageFace(name, heard, now)
        "sound" -> soundFace(name, m, around)
        "mics", "wall" -> deskFace(name, m)
        "buttons" -> buttonsFace(name, feed, m, around)
        "tally" -> tallyFace(name, m)
        else -> Face(name)
    }
    val said = around.said[feed.id].orEmpty()
    return if (lost) out.copy(note = AWAY, parts = outOfDate(feed.stream, out.parts)) else if (said.isNotEmpty()) out.copy(note = said) else out
}

/** A countdown that goes on without Relay is grey, as on a browser's display: its colours would say that all is well. */
private fun outOfDate(stream: String, parts: List<Part>): List<Part> {
    if (stream !in setOf("stage", "clock", "timers")) return parts
    val grey = parts.map { if (it is Part.Big) it.copy(tone = Tone.QUIET) else it }
    return if (stream == "stage") grey + Part.Words("Not hearing from Relay. This may be out of date.", Tone.WARN) else grey
}

private fun refusedWords(stream: String) = when (stream) {
    "service" -> "The service is not shown on this display. Allow it for this display on Relay's Panels page."
    "lyrics" -> "Relay is not offering lyrics. Switch them on for panels under ProPresenter in Relay."
    "timers" -> "Relay is not offering timers. Set up ProPresenter in Relay."
    "stage" -> "Relay is not offering the stage timer. Switch it on in Relay."
    "mics", "wall" -> "Relay is not offering the sound desks. Switch Audio Mixers on in Relay."
    "signage" -> "Signage is off in Relay"
    else -> "Relay is not offering this. It may be switched off, or Relay may need an update."
}

private fun clockFace(name: String, heard: Heard, around: Around, now: Double): Face {
    val m = heard.message
    val since = heard.since(now)
    val at = (m["server_time"].number ?: 0.0) + since
    return Face(name, parts = buildList {
        add(Part.Big(timeOfDay(at, m["utc_offset_s"].number ?: 0.0, around.hour24), Tone.PLAIN))
        m["speaker"]["left_s"].number?.let {
            val left = wholeSeconds(it - since, down = true)
            add(Part.Text(m["speaker"]["title"].text, Tone.QUIET))
            add(Part.Big(span(left), if (left <= (m["red_s"].number ?: 30.0)) Tone.BAD else if (left <= (m["amber_s"].number ?: 120.0)) Tone.WARN else Tone.GOOD))
        }
        m["next"]["starts_at"].number?.let {
            val left = wholeSeconds(it - at, down = true)
            add(Part.Rows(listOf(Cell("next", m["next"]["name"].text, "Next service", if (left > 0) "in ${span(left)}" else "now"))))
        }
    })
}

private fun stageFace(name: String, heard: Heard, now: Double): Face {
    val m = heard.message
    val up = m["kind"].text == "up"
    val running = m["running"].isTrue
    val server = (m["server_time"].number ?: 0.0) + heard.since(now)
    val label = m["label"].text
    val at = m["at"].number
    val seconds = if (running && at != null) wholeSeconds(if (up) server - at else at - server, down = !up) else m["held"].number ?: 0.0
    val idle = label.isEmpty() && (m["total"].number ?: 0.0) == 0.0 && !running && seconds == 0.0
    val tone = when {
        idle -> Tone.QUIET
        up -> Tone.PLAIN
        seconds <= (m["alert"].number ?: 0.0) -> Tone.BAD
        seconds <= (m["warn"].number ?: 0.0) -> Tone.WARN
        else -> Tone.GOOD
    }
    return Face(name, parts = buildList {
        if (label.isNotEmpty()) add(Part.Text(label, Tone.QUIET))
        add(Part.Big(span(seconds), tone))
        if (!idle && !running) add(Part.Text("Paused", Tone.QUIET))
        if (heard.cleared && heard.link != Heard.Link.LOST) add(Part.Words("Relay restarted and cleared the clock.", Tone.WARN))
        if (m["message"].exists && (m["message"]["until"].number ?: Double.MAX_VALUE) > server) add(Part.Words(m["message"]["text"].text, Tone.WARN))
    })
}

private fun timersFace(name: String, heard: Heard, now: Double): Face {
    val m = heard.message
    if (!m["enabled"].isTrue) return saying(name, "ProPresenter is not set up in Relay")
    if (!m["live"].isTrue) return saying(name, "ProPresenter is not answering")
    val rows = m["timers"].list
    if (rows.isEmpty()) return saying(name, "No timers to show")
    return Face(name, parts = rows.flatMap { row ->
        val state = row["state"].text
        val down = row["dir"].text != "up"
        val running = state == "running" || state == "overrunning"
        val moved = if (running) heard.since(now) else 0.0
        val seconds = wholeSeconds((row["value"].number ?: 0.0) + if (down) -moved else moved, down)
        val words = mapOf("complete" to "Finished", "overrunning" to "Overrunning", "overran" to "Overran", "running" to "")[state] ?: "Stopped"
        // Relay says the colour as of its message; a countdown can cross a limit before the next one.
        val tone = when {
            running && down -> if (seconds <= (m["red_s"].number ?: 0.0)) Tone.BAD else if (seconds <= (m["amber_s"].number ?: 0.0)) Tone.WARN else Tone.GOOD
            else -> mapOf("amber" to Tone.WARN, "red" to Tone.BAD, "over" to Tone.BAD)[row["level"].text] ?: if (running) Tone.GOOD else Tone.QUIET
        }
        listOf(Part.Text(joined(row["name"].text, words), Tone.QUIET), Part.Big(span(seconds), tone))
    })
}

private fun lyricsFace(name: String, m: Json): Face {
    if (!m["enabled"].isTrue) return saying(name, "Lyrics are switched off for panels")
    if (!m["live"].isTrue) return saying(name, "No song on screen")
    val next = m["next"].text.lines().filter { it.isNotBlank() }.joinToString(" ")
    return Face(m["title"].text.ifEmpty { name }, m["part"].text, Tone.QUIET, buildList {
        add(Part.Words(m["text"].text, Tone.PLAIN))
        if (next.isNotEmpty()) add(Part.Text("Next: $next", Tone.QUIET))
    })
}

private fun alertFace(name: String, m: Json): Face {
    val buttons = m["buttons"].list
    if (buttons.isEmpty()) return saying(name, "No alert buttons are set up in Relay")
    return Face(name, parts = listOf(Part.Tiles(buttons.map { b ->
        val state = b["state"].text
        val sub = when (state) {
            "on" -> "Calling" + (if (b["from"].text.isEmpty()) "" else " from ${b["from"].text}") + ". Tap to stop."
            "seen" -> "Seen" + (if (b["seen_on"].text.isEmpty()) "" else " on ${b["seen_on"].text}") + (if (b["reply"].text.isEmpty()) "" else ": ${b["reply"].text}")
            "missed" -> "Nobody answered"
            "cancelled" -> "Stopped"
            else -> ""
        }
        val tone = mapOf("on" to Tone.BAD, "seen" to Tone.GOOD, "missed" to Tone.WARN)[state] ?: Tone.PLAIN
        Cell(b["id"].id, b["name"].text, sub, tone = tone, lit = state == "on", act = Act.Alert(b["id"].id))
    })))
}

private fun buttonsFace(name: String, feed: Feed, m: Json, around: Around): Face {
    val buttons = m["buttons"].list
    val page = feed.raw["page"].string
    if (buttons.isEmpty()) return saying(name, if (page == null) "No buttons are set up in Relay" else "This page has no buttons now")
    val may = around.allowed.buttonKey != null
    val more = m["more"].int ?: 0
    return Face(
        m["title"].text.ifEmpty { name },
        note = if (!may) "This display may not press buttons. Allow it on Relay's Panels page." else if (more > 0) "$more more are not shown" else "",
        noteTone = if (may) Tone.QUIET else Tone.WARN,
        parts = listOf(Part.Tiles(buttons.map { b ->
            Cell(b["id"].id, b["label"].text, fill = colour(b["colour"].text), lit = b["on"].isTrue, act = if (may) Act.Button(page, b["id"].id) else null)
        })),
    )
}

private fun tallyFace(name: String, m: Json): Face {
    fun says(word: String, flood: Tone) = Face(m["name"].text.ifEmpty { name }, parts = listOf(Part.Big(word, Tone.PLAIN)), flood = flood)
    return when {
        m["active"].bool == false -> says("NO SWITCHER", Tone.QUIET)
        m["known"].bool == false -> says("NO SUCH CAMERA", Tone.QUIET)
        m["program"].isTrue -> says("ON AIR", Tone.BAD)
        m["preview"].isTrue -> says("PREVIEW", Tone.GOOD)
        else -> says("STANDBY", Tone.PLAIN)
    }
}

/** A mute the desk has not said is unknown, never drawn as open or muted. */
private fun mute(muted: Boolean?) = when (muted) {
    true -> "Muted" to Tone.BAD
    false -> "Open" to Tone.GOOD
    null -> "Not known" to Tone.QUIET
}

private fun deskFace(name: String, m: Json): Face {
    if (m["gone"].isTrue) return saying(name, "That sound desk is no longer set up")
    val wall = m["view"].text == "wall"
    val cells = m[if (wall) "strips" else "tiles"].list.mapIndexed { at, c ->
        val (words, tone) = mute(c["muted"].bool)
        val db = c["db"].number?.let { if (it <= -90) "-∞ dB" else "%.1f dB".format(Locale.ROOT, it) }.orEmpty()
        if (wall) Cell("$at", c["name"].text, words, joined(c["n"].id, db), tone, colour(c["colour"].text))
        else Cell("$at", c["who"].text, joined(c["role"].text, words), c["n"].id, tone)
    }
    val answers = m["connected"].isTrue
    return Face(
        m["name"].text.ifEmpty { name },
        note = if (answers) m["scene"].text else "The sound desk does not answer",
        noteTone = if (answers) Tone.QUIET else Tone.WARN,
        parts = listOf(if (cells.isEmpty()) Part.Text("Nothing to show", Tone.QUIET) else Part.Tiles(cells)),
    )
}

private fun soundFace(name: String, m: Json, around: Around): Face {
    val sound = m["sound"]
    if (!sound.exists) return saying(name, "No sound meter is on. Turn one on in Relay.")
    val sources = sound["sources"].fields.map { it.second }
    val r = if (sources.isEmpty()) sound else sources[Math.floorMod(around.meter, sources.size)]
    val mix = r["kind"].text == "mix"
    val calibrated = r["calibrated"].isTrue
    val spl = calibrated && !mix
    val level = r["a_slow"].number
    fun db(value: Double?) = value?.roundToInt()?.toString() ?: "--"
    val tone = when {
        !spl || level == null -> Tone.PLAIN
        level >= (r["limit_db"].number ?: Double.MAX_VALUE) -> Tone.BAD
        level >= (r["warn_db"].number ?: Double.MAX_VALUE) -> Tone.WARN
        else -> Tone.GOOD
    }
    val bands = r["bands"].list.mapNotNull { it.number }
    return Face(
        r["label"].text.ifEmpty { name },
        note = if (r["state"].text != "ok") "No signal on the meter input" else if (mix) "Mix level, not room SPL" else if (!calibrated) "Not calibrated: levels are relative" else "",
        parts = buildList {
            add(Part.Big("${db(level)} dB", tone))
            add(Part.Text(if (spl) "A slow, dB SPL" else "A slow", Tone.QUIET))
            if (bands.isNotEmpty()) add(Part.Bars(bands.map { ((it - 20) / 100).coerceIn(0.0, 1.0) }))
            add(Part.Rows(buildList {
                add(Cell("leq", "Average (Leq A)", value = db(r["leq_a"].number)))
                add(Cell("c", "C slow", value = db(r["c_slow"].number)))
                if (spl) add(Cell("limits", "Warning and limit", value = "${db(r["warn_db"].number)} and ${db(r["limit_db"].number)}"))
            }))
        },
        actions = if (sources.size > 1) listOf(Cell("next", "Next meter", act = Act.NextMeter)) else emptyList(),
    )
}

private fun statusFace(name: String, heard: Heard, now: Double): Face {
    val m = heard.message
    val server = (m["server_time"].number ?: 0.0) + heard.since(now)
    fun elapsed(from: Json) = from.number?.let { span((server - it).coerceAtLeast(0.0)) }.orEmpty()
    val streams = m["streams"].list
    val air = if (streams.isEmpty()) Part.Big("NOT WATCHED", Tone.QUIET) else when (m["on_air"].bool) {
        true -> Part.Big("ON AIR", Tone.BAD)
        false -> Part.Big("OFF AIR", Tone.QUIET)
        null -> Part.Big("UNKNOWN", Tone.QUIET)
    }
    val rows = buildList {
        streams.forEachIndexed { at, s ->
            val on = s["on_air"].bool
            val (health, tone) = mapOf("ok" to ("healthy" to Tone.GOOD), "warn" to ("needs a look" to Tone.WARN), "error" to ("trouble" to Tone.BAD))[s["health"].text] ?: ("standing by" to Tone.QUIET)
            add(Cell("s$at", s["label"].text, joined(health, s["viewers"].int?.let { "$it watching" }.orEmpty()),
                if (on == true) "live ${elapsed(s["live_since"])}".trim() else if (on == false) "off air" else "not known", tone))
        }
        if (m["recording"].exists) add(Cell("rec", "Recording", value = elapsed(m["recording"]["since"]), tone = Tone.BAD))
        val running = m["running"].isTrue
        add(Cell("captions", "Captions", value = if (running) "on ${elapsed(m["started_at"])}".trim() else "off", tone = if (running) Tone.GOOD else Tone.QUIET))
        val (input, tone) = mapOf("ok" to ("OK" to Tone.GOOD), "silent" to ("Silent" to Tone.WARN), "clipping" to ("Clipping" to Tone.BAD), "lost" to ("Lost" to Tone.BAD))[m["input"]["state"].text]
            ?: ("Off" to Tone.QUIET)
        add(Cell("input", "Audio input", m["input"]["dbfs"].number?.let { "${it.roundToInt()} dBFS" }.orEmpty(), input, tone))
        val languages = m["languages"].list.map { it.text }
        if (languages.isNotEmpty()) add(Cell("languages", "Languages", languages.joinToString(", "), "${languages.size}"))
        add(Cell("viewers", "Caption viewers", value = m["viewers"].int?.toString() ?: "--"))
        if (m["desk"]["scene"].text.isNotEmpty()) add(Cell("scene", "Desk scene", value = m["desk"]["scene"].text))
        m["desk"]["mics"].list.forEachIndexed { at, mic -> mute(mic["muted"].bool).let { (words, tone) -> add(Cell("m$at", mic["name"].text, value = words, tone = tone)) } }
    }
    return Face(name, parts = listOf(air, Part.Rows(rows)))
}

private fun serviceFace(name: String, heard: Heard, around: Around, now: Double): Face {
    val m = heard.message
    if (!m["followed"].isTrue) return saying(name, "Relay does not follow this service")
    val service = m["name"].text.ifEmpty { name }
    val reachable = m["reachable"].isTrue
    if (!m["plan"].exists) return saying(service, if (reachable) "No service planned today" else "Planning Center unreachable")
    val since = heard.since(now)
    val left = m["item_left_s"].number
    val over = m["service_over_s"].number
    val current = m["current_item"].id
    val next = m["next_item"].id
    val controller = m["controller"].text
    val rows = m["items"].list.map { item ->
        val id = item["id"].id
        val header = item["type"].text == "header"
        val length = item["length"].number ?: 0.0
        val order = item["sequence"].list.map { it.text }.filter { it.isNotEmpty() }.joinToString(", ").ifEmpty { item["arrangement"].text }
        val song = if (item["type"].text == "song") joined(item["key"].text.let { if (it.isEmpty()) "" else "Key $it" }, order) else ""
        val notes = item["notes"].list.map { n -> listOf(n["category"].text, n["content"].text).filter { it.isNotEmpty() }.joinToString(": ") }.filter { it.isNotEmpty() }
        Cell(id, item["title"].text, joined(if (id == next) "Next" else "", song), if (header || length <= 0) "" else span(length),
            if (header) Tone.QUIET else Tone.PLAIN, lit = id.isNotEmpty() && id == current, more = notes.joinToString("\n"))
    }
    val (state, tone) = when {
        !reachable -> "Planning Center unreachable" to Tone.WARN
        current.isEmpty() -> "Not live" to Tone.QUIET
        else -> {
            // The item's own time is already counted; only what it runs over is new.
            val at = over?.let { it + (since - (left ?: 0.0).coerceAtLeast(0.0)).coerceAtLeast(0.0) }
            val words = if (at == null) "Live" else if (abs(at) < 30) "Service on time" else "Service ${span(abs(at))} ${if (at > 0) "behind" else "ahead"}"
            joined(words, if (controller.isEmpty()) "" else "$controller is controlling") to if (at == null) Tone.QUIET else if (at >= 30) Tone.WARN else Tone.GOOD
        }
    }
    return Face(
        service, state, tone,
        parts = buildList {
            if (current.isNotEmpty() && left != null) {
                val shown = wholeSeconds(left - since, down = true)
                add(Part.Big(span(shown), if (shown < 0) Tone.BAD else if (shown <= 30) Tone.WARN else Tone.GOOD))
            }
            add(if (rows.isEmpty()) Part.Text("The plan is empty", Tone.QUIET) else Part.Rows(rows))
        },
        actions = when {
            around.allowed.controlKey == null -> emptyList()
            m["relay_controls"].isTrue -> listOf(
                Cell("previous", "Previous", act = Act.Service("previous", null)), Cell("next", "Next", lit = true, act = Act.Service("next", null)),
                Cell("release", "Release", act = Act.Service("release", null)),
            )
            else -> listOf(Cell("take", "Take control", act = Act.Service("take_control", if (controller.isEmpty()) null else "Take control from $controller?")))
        },
        current = current.ifEmpty { null },
    )
}

// ---------------------------------------------------------------- parent paging

/**
 * Parent paging as this display knows it. Children's names come over a connection to one certificate only: the one the operator
 * compared with the code shown here.
 */
data class Paging(val phase: Phase = Phase.CONNECTING, val code: String = "", val state: Json = Json(null)) {
    enum class Phase { CONNECTING, PAIR, NO_ROOM, OK, CHANGED, UNREACHABLE, NOT_OFFERED }

    /** The pages open now. */
    val pages get() = state["pages"].list.map { it["id"].id }.toSet()
}

private fun pagingFace(name: String, around: Around): Face {
    val paging = around.paging
    val said = around.said["paging"].orEmpty()
    fun says(words: String) = saying(name, words).copy(note = said)
    when (paging.phase) {
        Paging.Phase.CONNECTING -> return says("Connecting to Relay")
        Paging.Phase.NO_ROOM -> return says("This display's room is gone. Choose another in Relay.")
        Paging.Phase.UNREACHABLE -> return says("Relay did not answer")
        Paging.Phase.NOT_OFFERED -> return says("Parent paging is off in Relay")
        Paging.Phase.CHANGED -> return says("Relay's certificate is not the one this display was paired with. Choose Pair again, then pair it in Relay.")
            .copy(actions = listOf(Cell("pair", "Pair again", act = Act.PairAgain)))
        Paging.Phase.PAIR -> return Face(name, said, parts = listOf(
            Part.Text("To use parent paging here, open Parent paging in Relay, check that it shows this code, and pair this display with a room.", Tone.QUIET),
            Part.Big(paging.code, Tone.GOOD),
        ))
        Paging.Phase.OK -> Unit
    }
    val s = paging.state
    val names = s["kids"].list.associate { it["page"].id to it["name"].text }
    val pages = s["pages"].list.map { p ->
        val (status, tone) = mapOf("shown" to ("On screen" to Tone.GOOD), "sent" to ("Sent to ProPresenter" to Tone.GOOD), "pending" to ("Not on screen yet" to Tone.WARN))[p["status"].text]
            ?: ("Waiting for the booth" to Tone.WARN)
        Cell("p" + p["id"].id, names[p["id"].id] ?: p["code"].text, status, "Parent arrived", tone, lit = true, act = Act.Arrived(p["id"].id))
    }
    val kids = s["kids"].list.map { k ->
        val free = k["page"].id.isEmpty()
        Cell("k" + k["id"].id, k["name"].text, k["code"].text, if (free) "Page" else "Paged", if (free) Tone.PLAIN else Tone.GOOD, act = if (free) Act.Page(k["id"].id) else null)
    }
    val more = s["more"].int ?: 0
    return Face(s["room"].text.ifEmpty { name }, said.ifEmpty { s["note"].text }, parts = buildList {
        if (pages.isNotEmpty()) add(Part.Rows(pages))
        add(if (kids.isEmpty()) Part.Text("Nobody is checked in to this room", Tone.QUIET) else Part.Rows(kids))
        if (more > 0) add(Part.Text("$more more are not listed", Tone.QUIET))
    })
}

/** What a certificate and the key make to compare: the first 64 bits of the SHA-256 of what this returns. */
fun pairingWords(certificate: String, key: String) = certificate.lowercase(Locale.ROOT).replace(":", "") + ":" + key

fun pairingCode(sha256: String) = sha256.uppercase(Locale.ROOT).take(16).chunked(4).joinToString(" ")

// ---------------------------------------------------------------- presses

fun pressWords(status: Int, error: String): String = if (status in 200..299) "" else when (error) {
    "not_allowed", "bad_key", "unknown_panel" -> "This display may not do that"
    "too_fast" -> "Too fast: try again"
    "not_controlling" -> "Take control first"
    "no_plan", "not_followed", "not_connected" -> "No service to control"
    "unreachable" -> "Planning Center unreachable"
    "unknown_button" -> "That button is gone"
    else -> when (status) {
        0 -> "Relay did not answer"
        404 -> "Relay does not know that any more"
        502 -> "Nothing answered"
        else -> "Relay refused"
    }
}

// ---------------------------------------------------------------- alerts and messages sent to this display

/** `banner` is a line over what is shown, not all of the screen. It ends by itself at `until`, on this device's own seconds. */
data class Notice(val id: String, val isAlert: Boolean, val text: String, val from: String, val level: Level, val banner: Boolean, val until: Double) {
    enum class Level { INFO, ATTENTION, URGENT }
}

fun readNotice(old: List<Notice>, m: Json, now: Double): List<Notice> {
    val id = m["id"].id
    val kind = m["type"].text
    return when (kind) {
        "alert", "message" -> {
            val isAlert = kind == "alert"
            val level = Notice.Level.entries.firstOrNull { it.name.lowercase(Locale.ROOT) == m["level"].text } ?: if (isAlert) Notice.Level.URGENT else Notice.Level.INFO
            // A lost `alert_end` does not leave it up for ever.
            val until = now + (m["ends_in_s"].number ?: 60.0).coerceAtLeast(1.0) + 5
            val fresh = Notice(id, isAlert, m[if (isAlert) "to" else "text"].text, m["from"].text, level, !isAlert && m["banner"].isTrue, until)
            (old.filter { it.id != id || it.isAlert != isAlert } + fresh).takeLast(32)
        }
        "alert_end" -> old.filter { !it.isAlert || it.id != id }
        "message_end" -> old.filter { it.isAlert || it.id != id }
        else -> old
    }
}

/**
 * Whether a flashing notice is on its second colours at `now`. Once a second, never faster: more than three flashes a second can
 * bring on a seizure.
 */
fun isFlashed(level: Notice.Level, now: Double) = level != Notice.Level.INFO && (now * 2).toLong() % 2 == 1L

// ---------------------------------------------------------------- the lock

/** Whether what this display shows can be changed on it, as set on Relay's Panels page. What is no PIN opens nothing. */
data class Lock(val locked: Boolean = false, val pin: String = "", val openFor: Double = 300.0) {
    constructor(policy: Json) : this(policy["lock"].isTrue, policy["pin"].text.takeIf(::isPin).orEmpty(), (policy["unlock_s"].number ?: 300.0).coerceAtLeast(30.0))
}

// ---------------------------------------------------------------- talking

const val TALK_RATE = 24_000

/** One microphone's sound, made what Relay hears: 24 kHz. */
fun toLane(pcm: ShortArray, rate: Int): ShortArray {
    if (rate <= 0 || rate == TALK_RATE || pcm.isEmpty()) return pcm
    return ShortArray((pcm.size.toLong() * TALK_RATE / rate).toInt()) { i ->
        val at = i.toDouble() * rate / TALK_RATE
        val before = pcm[at.toInt()].toDouble()
        val after = pcm[(at.toInt() + 1).coerceAtMost(pcm.size - 1)]
        (before + (after - before) * (at - at.toInt())).roundToInt().toShort()
    }
}

/** What is said while the button is held, cut into requests that go out one at a time and in order. */
class TalkQueue {
    class Piece(val seq: Int, val pcm: ShortArray, val end: Boolean)

    private var waiting = ShortArray(0)
    private var seq = 0

    @get:Synchronized
    var released = false
        private set

    /** With this much waiting, the network is too slow to be heard in time. */
    val isTooSlow @Synchronized get() = waiting.size > TOO_MUCH

    /** Let go before anything was heard: there is nothing to tell Relay. */
    val isEmpty @Synchronized get() = released && seq == 0 && waiting.isEmpty()

    @Synchronized
    fun hear(pcm: ShortArray) {
        if (!released) waiting += pcm
    }

    @Synchronized
    fun letGo() {
        released = true
    }

    /** The next request, or null while there is too little to send. */
    @Synchronized
    fun next(): Piece? {
        if (!released && waiting.size < LEAST) return null
        val part = waiting.copyOfRange(0, waiting.size.coerceAtMost(MOST))
        waiting = waiting.copyOfRange(part.size, waiting.size)
        return Piece(seq++, part, released && waiting.isEmpty())
    }

    private companion object {
        /** Sent as soon as a tenth of a second is said, and never more than Relay takes at once. */
        const val LEAST = TALK_RATE / 10
        const val MOST = TALK_RATE / 5
        const val TOO_MUCH = TALK_RATE * 6
    }
}

fun talkWords(status: Int, code: String): String? = when (status) {
    200 -> null
    403 -> "This display may not talk"
    404 -> "Talkback is off"
    409 -> if (code == "too_long") "Stopped at 30 seconds" else if (code == "busy") "Talkback is busy" else "Relay cannot transcribe"
    else -> "Not sent: $AWAY"
}
