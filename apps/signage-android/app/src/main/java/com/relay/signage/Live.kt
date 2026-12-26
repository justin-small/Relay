package com.relay.signage

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.format.DateFormat
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/** Seconds since this device started: a clock nobody sets. */
fun clockNow(): Double = SystemClock.elapsedRealtime() / 1000.0

/** One of Relay's streams and what has been heard on it. Feeds that read the same stream share it. */
class Channel(val query: String) {
    val heard = Heard()
    internal var flow: Flow? = null
    internal var wait = 1.0
    internal var last: String? = null
    internal var on = true
}

/**
 * A live display. It joins Relay's Panels page as a caption panel does and shows any of the feeds a panel can, with a phone's,
 * tablet's or TV's room for them. Everything here runs on the main thread; what waits for the network does so on `pool`.
 *
 * `about` is what signage is told about this device, `missing` is called when Relay may have moved, and `changed` when there is
 * something new to draw.
 */
class Live(
    private val activity: Activity, private val settings: Settings, relay: RelayServer, private val deviceName: String, private val about: JSONObject,
    private val missing: () -> Unit,
) {
    enum class Link { SEARCHING, OPEN, AWAY, WRONG_NAME, FULL }

    /** What is being said on a talk feed, or how the last talk went. */
    data class Talking(val feed: String, val words: String, val held: Boolean)

    var changed: () -> Unit = {}
    var relay = relay
        private set
    var link = Link.SEARCHING
        private set
    var name = ""
        private set
    var offers = Json(null)
        private set
    var allowed = Allowed()
        private set
    var feeds: List<Feed> = readFeeds(Json.read(settings.feeds.orEmpty()))
        private set
    var notices: List<Notice> = emptyList()
        private set
    var talking: Talking? = null
        private set
    var problem: Int? = null
        private set
    private var lock = Lock(Json.read(settings.policy.orEmpty()))
    var isLocked = lock.locked
        private set
    var isChoosing = feeds.isEmpty()
        set(value) {
            field = value
            problem = null
            changed()
        }
    var scale: Double = settings.scale
        set(value) {
            field = value.coerceIn(0.6, 3.0)
            settings.scale = field
            changed()
        }

    val canTalk: Boolean = activity.packageManager.hasSystemFeature(PackageManager.FEATURE_MICROPHONE)
    val pool = Executors.newCachedThreadPool()
    private val main = Handler(Looper.getMainLooper())
    private val id = settings.panel
    private val hour24 = DateFormat.is24HourFormat(activity)
    private val channels = mutableMapOf<String, Channel>()
    private var paging = Paging()
    private var said = mapOf<String, String>()
    private var meter = 0

    /** Raised at every start and stop: an answer to an older question is dropped. */
    private var round = 0
    private var running = false
    private var misses = 0
    private var events: Flow? = null
    private var pagingOn = false
    private var pagingMisses = 0
    private var pagingLink: PagingLink? = null
    private var knownPages: Set<String>? = null
    private val pressing = mutableSetOf<String>()
    private var openUntil = 0.0
    private var wrong = 0
    private var waitUntil = 0.0
    private var touchedAt = clockNow()
    private var talker: Talker? = null

    // ---------------------------------------------------------------- coming and going
    fun start() {
        if (running) return
        running = true
        round++
        checkInNow()
        followEvents()
        askOffers()
        tick()
        follow()
    }

    fun stop() {
        if (!running) return
        letGo()
        running = false
        round++
        main.removeCallbacksAndMessages(null)
        events?.stop()
        events = null
        channels.keys.toList().forEach(::drop)
        pagingOn = false
        pressing.clear()
        said = emptyMap()
        notices = emptyList()
    }

    fun close() {
        stop()
        pool.shutdown()
    }

    private fun later(seconds: Double, work: () -> Unit) = main.postDelayed(work, (seconds * 1000).toLong())

    /** Waits for `work` away from the main thread, and drops the answer when this display has stopped since. */
    private fun <T> ask(work: () -> T, then: (T) -> Unit) {
        val asked = round
        pool.execute {
            val answer = work()
            main.post { if (asked == round) then(answer) }
        }
    }

    private fun post(url: String, body: JSONObject): Reply? = try {
        Http.post(url, body)
    } catch (_: IOException) {
        null
    }

    private fun tick() {
        val now = clockNow()
        if (notices.any { it.until <= now }) {
            notices = notices.filter { it.until > now }
            changed()
        }
        if (lock.locked && !isLocked && now >= openUntil) {
            isLocked = true
            isChoosing = feeds.isEmpty()
        }
        later(1.0, ::tick)
    }

    fun touched() {
        touchedAt = clockNow()
        if (lock.locked && !isLocked) openUntil = touchedAt + lock.openFor
    }

    private fun base(port: Int? = relay.viewer) = port?.let { Address(relay.address.host, it).base }

    // ---------------------------------------------------------------- Relay's Panels page
    private val sayCheckIn = Runnable { checkInOnce() }

    private fun checkInNow(after: Double = 0.0) {
        main.removeCallbacks(sayCheckIn)
        main.postDelayed(sayCheckIn, (after * 1000).toLong())
    }

    private class CheckedIn(val port: Int, val answer: Json, val link: Link)

    private fun checkInOnce() {
        if (!running) return
        val known = relay.viewer
        val lookFor = known == null || misses >= 3
        val body = checkIn(id, deviceName, BuildConfig.VERSION_NAME, feeds, settings.feedRev, clockNow(), clockNow() - touchedAt)
        val address = relay.address
        ask({
            val ports = listOfNotNull(known).toMutableList()
            if (lookFor) {
                // Relay says where its live pages are; an older one, or one with Signage off, is looked for where it usually is.
                post("${address.base}/signage/_/device", about)?.takeIf { it.status == 200 }?.let { Json.read(it.text)["viewer_port"].int }?.let(ports::add)
                ports += listOf(address.port, 80, 8080)
            }
            var why = Link.AWAY
            for (port in ports.distinct()) {
                val reply = post("${Address(address.host, port).base}/api/panels/checkin", body) ?: continue
                val answer = Json.read(reply.text)
                if (reply.status == 200 && answer["ok"].isTrue) return@ask CheckedIn(port, answer, Link.OPEN)
                if (reply.status == 421) why = Link.WRONG_NAME
                if (reply.status in setOf(409, 429, 503)) why = Link.FULL
            }
            CheckedIn(0, Json(null), why)
        }) { checkedIn(it) }
    }

    private fun checkedIn(said: CheckedIn) {
        if (said.link != Link.OPEN) {
            misses++
            // One lost message is not worth telling anyone about.
            if (misses > 1 || link == Link.SEARCHING) link = said.link
            checkInNow(AGAIN)
            changed()
            if (misses >= 3) missing()
            return
        }
        misses = 0
        checkInNow(EVERY)
        if (relay.viewer != said.port) {
            relay = relay.copy(viewer = said.port)
            settings.relay = relay
        }
        link = Link.OPEN
        name = said.answer["name"].text
        allow(Allowed(said.answer["service"]))
        take(said.answer["policy"])
        if (said.answer["set_feed"].exists) choose(said.answer["set_feed"])
        follow()
        changed()
    }

    /** Follows what Relay sends this display by name: what to show, and alerts. */
    private fun followEvents() {
        val base = base()
        if (!running) return
        if (link != Link.OPEN || base == null) return later(1.0, ::followEvents).let { }
        val asked = round
        val reader = EventReader()
        fun here(work: () -> Unit) = main.post { if (asked == round) work() }
        events = Flow(pool, "$base/api/panels/$id/events", SILENCE_MS, { status -> if (status == 404) here { checkInNow() } },
            { data, n -> reader.read(data, n).let { all -> if (all.isNotEmpty()) here { all.forEach(::take) } } },
            { here { later(2.0, ::followEvents) } }).also { it.start() }
    }

    private fun event(m: Json) {
        when (m["type"].text) {
            "set_feed" -> choose(m)
            "service_mode" -> allow(Allowed(m))
            "panel_policy" -> policy(m)
            "reboot" -> {
                // Restart on the Panels page: an app cannot restart its device, so every connection starts afresh.
                stop()
                start()
            }
            "alert", "alert_end", "message", "message_end" -> {
                val before = notices.size
                notices = readNotice(notices, m, clockNow())
                if (notices.size > before) Tune.of(notices.last().level)?.let(::play)
            }
        }
        changed()
    }

    private fun take(m: Json) = if (m["type"].exists) event(m) else policy(m)

    private fun allow(now: Allowed) {
        if (now == allowed) return
        // What Relay would not show before, it may now.
        if (now.showsService != allowed.showsService) channels.keys.filter { it.startsWith("stream=service") }.forEach(::drop)
        allowed = now
        follow()
    }

    /** The operator chose what this shows, on the Panels page. */
    private fun choose(set: Json) {
        val rev = set["rev"].int ?: return
        if (rev == settings.feedRev) return
        settings.feedRev = rev
        show(readFeeds(set["feeds"]))
        isChoosing = feeds.isEmpty()
        checkInNow()
    }

    private fun policy(said: Json) {
        if (!said.exists) return
        val now = Lock(said)
        if (now == lock) return
        settings.policy = said.toString()
        lock = now
        isLocked = now.locked
        if (isLocked && feeds.isNotEmpty()) isChoosing = false
    }

    private fun askOffers() {
        val base = base()
        if (!running) return
        if (base == null) return later(1.0, ::askOffers).let { }
        ask({
            try {
                Http.get("$base/api/targets?whole=1").takeIf { it.status == 200 }?.let { Json.read(it.text) }
            } catch (_: IOException) {
                null
            }
        }) { now ->
            if (now != null && now != offers) {
                offers = now
                follow()
                changed()
            }
            later(if (offers.exists) 10.0 else 2.5, ::askOffers)
        }
    }

    // ---------------------------------------------------------------- the feeds
    private fun show(now: List<Feed>) {
        feeds = now
        settings.feeds = JSONArray(now.map { it.raw.raw }).toString()
        follow()
        changed()
    }

    fun isShown(feed: Feed) = feeds.any { it.id == feed.id }

    fun toggle(feed: Feed) {
        if (isLocked) return
        show(if (isShown(feed)) feeds.filter { it.id != feed.id } else feeds + feed)
        // Ticking three feeds is one change to tell Relay about.
        checkInNow(1.5)
    }

    private fun heard(feed: Feed) = resolved(feed, offers).first.query?.let { channels[it] }?.heard ?: NOTHING

    fun face(feed: Feed): Face = face(feed, heard(feed), Around(offers, allowed, paging, said, meter, hour24), clockNow())

    /** What was last said on a feed that is not drawn as a face. */
    fun message(feed: Feed): Heard = heard(feed)

    /** One reader for each stream the feeds need, and none for one they do not. */
    private fun follow() {
        if (!running || relay.viewer == null) return
        val wanted = feeds.mapNotNull { resolved(it, offers).first.query }.toSet()
        channels.keys.filter { it !in wanted }.forEach(::drop)
        for (query in wanted) if (query !in channels) channels[query] = Channel(query).also(::read)
        val pages = feeds.any { it.stream == "paging" }
        if (pages && !pagingOn) {
            pagingOn = true
            knownPages = null
            askPaging()
        } else if (!pages && pagingOn) {
            pagingOn = false
            // Names are not kept where nobody asked for them.
            paging = Paging()
        }
    }

    private fun drop(query: String) {
        channels.remove(query)?.let {
            it.on = false
            it.flow?.stop()
        }
    }

    /** Reads a stream until it ends, and waits before the next try. */
    private fun read(channel: Channel) {
        if (!channel.on) return
        val base = base() ?: return
        val from = channel.last?.takeIf { channel.query.startsWith("stream=trans") }?.let { "&last_id=${safe(it)}" }.orEmpty()
        val reader = EventReader()
        var refused = false
        fun here(work: () -> Unit) = main.post {
            if (channel.on) {
                work()
                changed()
            }
        }
        channel.flow = Flow(pool, "$base/stream?${channel.query}&panel=$id$from", SILENCE_MS, { status ->
            refused = status in 400..499
            if (status == 200) here { channel.heard.link = Heard.Link.OPEN }
        }, { data, n ->
            val all = reader.read(data, n)
            val last = reader.last
            if (all.isNotEmpty()) here {
                channel.wait = 1.0
                channel.last = last ?: channel.last
                all.forEach { channel.heard.read(it, clockNow()) }
            }
        }) {
            here {
                if (channel.heard.link == Heard.Link.OPEN) channel.heard.seen = clockNow()
                channel.heard.link = if (refused) Heard.Link.REFUSED else Heard.Link.LOST
                // An unknown display is refused some feeds: being known again comes first.
                later(if (refused) 5.0 else channel.wait) { read(channel) }
                channel.wait = (channel.wait * 2).coerceAtMost(30.0)
            }
        }.also { it.start() }
    }

    // ---------------------------------------------------------------- presses
    fun press(act: Act, feed: Feed) {
        touched()
        val (path, body) = when (act) {
            Act.NextMeter -> {
                meter++
                return changed()
            }
            Act.PairAgain -> {
                val link = openPaging()
                paging = Paging()
                changed()
                return ask({ link.forget() }) { askPagingOnce {} }
            }
            is Act.Page -> return page("page", JSONObject().put("kid", act.kid))
            is Act.Arrived -> return page("arrived", JSONObject().put("page", act.page))
            is Act.Button -> "/api/panels/$id/" + (act.page?.let { "pages/${safe(it)}/" } ?: "buttons/") + safe(act.id) to JSONObject().put("key", allowed.buttonKey.orEmpty())
            is Act.Alert -> "/api/alerts/${safe(act.id)}/send" to JSONObject().put("panel", id)
            is Act.Service -> "/api/panels/$id/service/${act.action}" to JSONObject().put("key", allowed.controlKey.orEmpty()).put("type", feed.raw["service_type"].id)
        }
        val base = base() ?: return
        if (!running || !pressing.add(feed.id)) return
        say("Sending…", feed.id, stays = true)
        ask({ post(base + path, body) }) {
            pressing.remove(feed.id)
            say(pressWords(it?.status ?: 0, it?.let { reply -> Json.read(reply.text)["error"].text }.orEmpty()), feed.id)
        }
    }

    /** How a press went, for a few seconds. */
    private fun say(words: String, feed: String, stays: Boolean = false) {
        said = if (words.isEmpty()) said - feed else said + (feed to words)
        changed()
        if (stays || words.isEmpty()) return
        later(5.0) {
            if (said[feed] == words) {
                said = said - feed
                changed()
            }
        }
    }

    // ---------------------------------------------------------------- parent paging
    private fun openPaging() = pagingLink ?: PagingLink(settings.paging) { settings.paging = it }.also { pagingLink = it }

    private fun askPaging() {
        if (!running || !pagingOn) return
        askPagingOnce { later(5.0, ::askPaging) }
    }

    private fun askPagingOnce(then: () -> Unit) {
        if (!offers.exists) return later(1.0, then).let { }
        val port = offers["paging"]["port"].int
        if (port == null) {
            paging = Paging(Paging.Phase.NOT_OFFERED)
            changed()
            return then()
        }
        val link = openPaging()
        ask({
            val answer = link.post(relay.address.host, port, "/paging/_panel/state", JSONObject().put("panel", id).put("whole", true))
            if (answer is PagingLink.Answer.Answered && answer.status == 200 && answer.said["state"].text in setOf("ok", "no_room")) link.paired()
            answer to link.code
        }) { (answer, code) ->
            if (pagingOn) paged(answer, code)
            then()
        }
    }

    private fun paged(answer: PagingLink.Answer, code: String) {
        val state = (answer as? PagingLink.Answer.Answered)?.takeIf { it.status == 200 }?.said
        pagingMisses = if (state != null) 0 else pagingMisses + 1
        when {
            answer == PagingLink.Answer.Changed -> paging = Paging(Paging.Phase.CHANGED)
            // The list stays for one missed answer.
            state == null -> if (pagingMisses > 1 || paging.phase != Paging.Phase.OK) paging = Paging(Paging.Phase.UNREACHABLE)
            state["state"].text == "pair" -> paging = Paging(Paging.Phase.PAIR, code)
            state["state"].text == "no_room" -> paging = Paging(Paging.Phase.NO_ROOM)
            state["state"].text == "ok" -> {
                paging = Paging(Paging.Phase.OK, state = state)
                val pages = paging.pages
                if (knownPages?.containsAll(pages) == false) play(Tune.PAGE)
                knownPages = pages
            }
            else -> paging = Paging(Paging.Phase.UNREACHABLE)
        }
        changed()
    }

    private fun page(what: String, body: JSONObject) {
        val port = offers["paging"]["port"].int ?: return
        if (!running || !pressing.add("paging")) return
        say("Sending…", PAGING, stays = true)
        val link = openPaging()
        ask({ link.post(relay.address.host, port, "/paging/_panel/$what", body.put("panel", id)) }) { answer ->
            pressing.remove("paging")
            say(when {
                answer !is PagingLink.Answer.Answered -> "Relay did not answer"
                answer.status == 200 -> ""
                else -> answer.said["error"].text.ifEmpty { "Relay refused" }
            }, PAGING)
            askPagingOnce {}
        }
    }

    // ---------------------------------------------------------------- alerts and messages
    fun close(notice: Notice) {
        touched()
        notices = notices.filter { it != notice }
        changed()
        if (notice.isAlert) acknowledge(notice.id, 5)
    }

    /** Whoever called is waiting to hear that someone saw it. */
    private fun acknowledge(alert: String, tries: Int) {
        val base = base() ?: return
        ask({ post("$base/api/alerts/ack", JSONObject().put("id", alert).put("panel", id)) }) {
            if ((it == null || it.status >= 500) && tries > 1) later(2.0) { acknowledge(alert, tries - 1) }
        }
    }

    private fun play(tune: Tune) = pool.execute {
        val pcm = tune.pcm
        try {
            val track = AudioTrack(
                AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build(),
                AudioFormat.Builder().setSampleRate(Tune.RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build(),
                pcm.size * 2, AudioTrack.MODE_STATIC, 0,
            )
            track.write(pcm, 0, pcm.size)
            track.play()
            Thread.sleep(pcm.size * 1000L / Tune.RATE + 300)
            track.release()
        } catch (e: IllegalStateException) {
            Log.w(TAG, "the tone could not be played", e)
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "the tone could not be played", e)
        }
    }

    // ---------------------------------------------------------------- the lock
    val hasLockPin get() = lock.pin.isNotEmpty()

    fun unlock(typed: String) {
        touched()
        val now = clockNow()
        if (now < waitUntil) {
            problem = R.string.lock_wait
        } else if (hasLockPin && typed == lock.pin) {
            wrong = 0
            problem = null
            openUntil = now + lock.openFor
            isLocked = false
        } else {
            wrong++
            if (wrong % PIN_TRIES == 0) waitUntil = now + 60
            problem = R.string.pin_wrong
        }
        changed()
    }

    // ---------------------------------------------------------------- talking
    fun hold(feed: Feed) {
        touched()
        if (talking?.held == true) return
        val key = allowed.talkKey
        val base = base()
        fun not(words: String) {
            talking = Talking(feed.id, words, false)
            changed()
        }
        if (key == null || base == null || !running) return not("This display may not talk. Allow it on Relay's Panels page.")
        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            activity.requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            return not("Allow the microphone, then hold the button and talk")
        }
        talking = Talking(feed.id, "Starting…", true)
        val headers = mapOf("x-panel" to id, "x-talk-key" to key, "x-talk-id" to randomHex(), "x-talk-lane" to feed.raw["lane"].text)
        val fresh = Talker("$base/talkback/_panel/talk", headers)
        fresh.say = { words, over ->
            main.post {
                if (talker === fresh) {
                    talking = Talking(feed.id, words, !over && talking?.held == true)
                    if (over) talker = null
                    changed()
                }
            }
        }
        talker = fresh
        try {
            pool.execute(fresh::listen)
            pool.execute(fresh::send)
        } catch (_: RejectedExecutionException) {
            talker = null
        }
        changed()
    }

    fun letGo() {
        talking = talking?.copy(held = false)
        talker?.letGo()
        changed()
    }

    private companion object {
        const val TAG = "Live"
        const val EVERY = 30.0
        const val AGAIN = 8.0
        const val SILENCE_MS = 45_000
        const val PIN_TRIES = 5
        val PAGING = "paging"
        val NOTHING = Heard()
    }
}

/** Sends what is said while a button is held. */
private class Talker(private val url: String, private val headers: Map<String, String>) {
    var say: (String, Boolean) -> Unit = { _, _ -> }
    private val queue = TalkQueue()

    @Volatile
    private var isOver = false

    fun letGo() = queue.letGo()

    @SuppressLint("MissingPermission") // asked for before the button starts one
    fun listen() {
        // Every device records at 44100; most prefer 48000.
        for (rate in listOf(48_000, 44_100)) {
            val least = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            if (least <= 0) continue
            val from = try {
                AudioRecord(MediaRecorder.AudioSource.MIC, rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(least, rate / 2))
            } catch (_: IllegalArgumentException) {
                continue
            }
            try {
                if (from.state != AudioRecord.STATE_INITIALIZED) continue
                from.startRecording()
                if (from.recordingState != AudioRecord.RECORDSTATE_RECORDING) continue
                say("Talking", false)
                val block = ShortArray(rate / 50)
                while (!isOver && !queue.released) {
                    val n = from.read(block, 0, block.size)
                    if (n < 0) break
                    queue.hear(toLane(block.copyOf(n), rate))
                }
                from.stop()
                // It stopped by itself: what was heard is still sent.
                queue.letGo()
                return
            } catch (_: IllegalStateException) {
                continue
            } finally {
                from.release()
            }
        }
        end("No microphone")
    }

    /** One piece at a time, in order: Relay refuses a press with a gap in it. */
    fun send() {
        while (!isOver) {
            if (queue.isEmpty) return end("Hold the button and talk")
            if (queue.isTooSlow) return end("Not sent: the network is too slow")
            val piece = queue.next()
            if (piece == null) {
                Thread.sleep(20)
                continue
            }
            val bytes = ByteArray(piece.pcm.size * 2) { i -> (piece.pcm[i / 2].toInt() shr if (i % 2 == 0) 0 else 8).toByte() }
            val more = mapOf("x-talk-seq" to "${piece.seq}") + if (piece.end) mapOf("x-talk-end" to "1") else emptyMap()
            val reply = try {
                Http.send(url, bytes, headers + more)
            } catch (_: IOException) {
                null
            }
            talkWords(reply?.status ?: 0, reply?.let { Json.read(it.text)["code"].text }.orEmpty())?.let { return end(it) }
            if (piece.end) return end("Sent")
        }
    }

    private fun end(words: String) {
        if (isOver) return
        isOver = true
        say(words, true)
    }
}
