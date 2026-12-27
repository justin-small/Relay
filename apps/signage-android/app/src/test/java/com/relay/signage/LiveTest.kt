package com.relay.signage

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What a live display makes of Relay's messages. `LiveTests.swift` in the Apple app checks the same things. */
class LiveTest {
    private fun heard(message: String, link: Heard.Link = Heard.Link.OPEN) = Heard().apply {
        read(Json.read(message), 100.0)
        this.link = link
    }

    private fun shown(feed: Feed, message: String, around: Around = Around(), after: Double = 0.0, link: Heard.Link = Heard.Link.OPEN) =
        face(feed, heard(message, link), around, 100 + after)

    private fun bigs(face: Face) = face.parts.filterIsInstance<Part.Big>().map { it.text }
    private fun tones(face: Face) = face.parts.filterIsInstance<Part.Big>().map { it.tone }
    private fun words(face: Face) = face.parts.filterIsInstance<Part.Text>().map { it.text }
    private fun cells(face: Face) = face.parts.flatMap { if (it is Part.Rows) it.cells else if (it is Part.Tiles) it.cells else emptyList() }

    // ---------------------------------------------------------------- feeds
    @Test
    fun `feeds are kept as they came`() {
        val sent = Json.read("""[{"stream":"translation","lang":"SPANISH","at":[0,0,6,6]},{"stream":"wall","desk":"aa","page":1},{"stream":"wall","desk":"aa","page":2},{"nothing":1},{"stream":"new thing"}]""")
        val feeds = readFeeds(sent)
        assertEquals("a desk is one feed here", listOf("translation", "wall", "new thing"), feeds.map { it.stream })
        assertEquals("with the place it has on a panel, which this app does not use", sent.list[0], feeds[0].raw)
        assertEquals("stream=translation&lang=SPANISH", feeds[0].query)
        assertEquals("stream=desk&view=wall&desk=aa&page=1&whole=1", feeds[1].query)
        assertNull(feeds[2].query)
        assertEquals(listOf("This app cannot show this feed. Update the app."), words(face(feeds[2], Heard(), Around(), 0.0)))
        assertEquals("stream=translation&lang=A%26b%3Dc", Feed("translation", "lang" to "A&b=c").query)
    }

    @Test
    fun `choices are what Relay offers`() {
        val offers = Json.read("""
            {"source":{"label":"English","iso":"en"},"live":[{"target":"ARABIC","label":"Arabic","iso":"ar"}],"service":[{"service_type":"7","label":"Sunday"}],
             "propresenter":{"lyrics":true,"timers":false},"status":true,"clock":true,"stage":true,"buttons":true,"button_pages":[{"page":"ab","name":"Lights"}],
             "tally":[{"n":2,"name":"Left"}],"signage":[{"screen":1,"name":"Lobby"}],"video":[{"video":3,"name":"Stage"}],
             "desks":[{"ref":"dd","name":"FOH","pages":4}],"talk":[{"lane":"l1","name":"Band"}],"paging":{"port":8443}}""")
        var allowed = Allowed()
        fun titles() = choices(offers, allowed, false).map { group -> group.feeds.map { title(it, offers) } }
        assertEquals(listOf(listOf("English", "Arabic"), listOf("Lyrics", "Stage timer", "Clock"), listOf("Lobby", "Stage"), listOf("Sound level", "Microphones", "FOH"),
            listOf("Alerts", "Status", "Buttons", "Lights", "Left", "Parent paging")), titles())
        allowed = Allowed(Json.read("""{"mode":"show","key":"kk","talk_key":"tt"}"""))
        assertNull("showing the service is not running it", allowed.controlKey)
        assertEquals("Sunday", titles()[1].first())
        assertTrue(choices(offers, allowed, true).last().feeds.any { title(it, offers) == "Band" })
        assertEquals(listOf("transcription", "alert"), choices(Json(null), Allowed(), true).flatMap { it.feeds }.map { it.stream })
    }

    @Test
    fun `a language that is not live falls back`() {
        val spanish = Feed("translation", "lang" to "SPANISH")
        val arabic = Feed("translation", "lang" to "ARABIC")
        val offers = Json.read("""{"source":{"iso":"en"},"live":[{"target":"ARABIC","label":"Arabic","iso":"ar"}]}""")
        assertEquals("before Relay said what is live, the choice is tried", spanish, resolved(spanish, Json(null)).first)
        assertEquals(Feed.transcription to "Spanish is not live", resolved(spanish, offers))
        assertEquals(arabic, resolved(arabic, offers).first)
        assertTrue(isRightToLeft(arabic, offers))
        assertFalse(isRightToLeft(Feed.transcription, offers))
        assertFalse(shown(spanish, """{"type":"snapshot","lines":[],"open":""}""", Around(offers)).rightToLeft)
    }

    @Test
    fun `captions show words as they are said`() {
        var captions = Captions()
        fun read(text: String) {
            captions = captions.read(Json.read(text))
        }
        read("""{"type":"snapshot","lines":[{"seq":1,"text":"One."}],"open":"Tw"}""")
        read("""{"seq":2,"delta":"o","final":false}""")
        assertEquals("Two", captions.open)
        read("""{"seq":2,"delta":"x","text":"Two and","final":false}""")
        assertEquals("the whole line wins over a piece", "Two and", captions.open)
        read("""{"seq":2,"text":"Two.","final":true}""")
        read("""{"seq":2,"text":"Two.","final":true}""")
        assertEquals("a line that comes twice is there once", listOf("One.", "Two."), captions.lines.map { it.text })
        assertEquals("", captions.open)
        for (n in 3..600) read("""{"seq":$n,"text":"x","final":true}""")
        assertEquals(500, captions.lines.size)
    }

    // ---------------------------------------------------------------- time
    @Test
    fun `times are written`() {
        assertEquals(listOf("1:05", "1:02:05", "-0:05", "0:00", "0:00"), listOf(65.0, 3725.0, -5.0, -0.4, 0.0).map(::span))
        assertEquals("not over until it is", 1.0, wholeSeconds(0.2, true), 0.0)
        assertEquals(59.0, wholeSeconds(59.9, false), 0.0)
        assertEquals("5:13:20 PM", timeOfDay(1_700_000_000.0, -18_000.0, false))
        assertEquals("22:13:20", timeOfDay(1_700_000_000.0, 0.0, true))
        assertEquals("12:00:00 AM", timeOfDay(0.0, 0.0, false))
    }

    @Test
    fun `the clock counts on from Relay's time`() {
        val at = shown(Feed("clock"),
            """{"type":"clock","utc_offset_s":0,"server_time":1700000000,"next":{"name":"Late","starts_at":1700000100},"speaker":{"title":"Sermon","left_s":125},"amber_s":120,"red_s":30}""",
            Around(hour24 = true), 10.0)
        assertEquals(listOf("22:13:30", "1:55"), bigs(at))
        assertEquals(Tone.WARN, tones(at)[1])
        assertEquals(listOf("in 1:30"), cells(at).map { it.value })
    }

    @Test
    fun `the stage timer`() {
        val stage = Feed("stage")
        val talk = """{"type":"stage","kind":"down","label":"Talk","running":true,"at":1060,"server_time":1000,"total":60,"warn":30,"alert":10}"""
        val running = shown(stage, talk, after = 55.0)
        assertEquals(listOf("0:05") to listOf(Tone.BAD), bigs(running) to tones(running))
        assertEquals(listOf("Talk"), words(running))
        assertEquals(listOf("-0:05"), bigs(shown(stage, talk, after = 65.0)))
        val idle = shown(stage, """{"type":"stage","kind":"down","label":"","running":false,"held":0,"total":0,"warn":30,"alert":10}""")
        assertEquals("no timer set is not a timer that ran out", listOf(Tone.QUIET), tones(idle))
        val message = """{"type":"stage","kind":"up","label":"Up","running":false,"held":61,"total":0,"server_time":1000,"message":{"text":"Wrap up","until":1010}}"""
        assertTrue(Part.Words("Wrap up", Tone.WARN) in shown(stage, message).parts)
        assertFalse(Part.Words("Wrap up", Tone.WARN) in shown(stage, message, after = 11.0).parts)
    }

    @Test
    fun `a stage timer without Relay counts on in grey and says why`() {
        val talk = """{"type":"stage","kind":"down","label":"Talk","running":true,"at":1060,"server_time":1000,"total":60,"warn":30,"alert":10,"run":"a"}"""
        val lost = shown(Feed("stage"), talk, after = 5.0, link = Heard.Link.LOST)
        assertEquals(listOf("0:55") to listOf(Tone.QUIET), bigs(lost) to tones(lost))
        assertTrue(Part.Words("Not hearing from Relay. This may be out of date.", Tone.WARN) in lost.parts)
        val timers = """{"type":"pptimers","enabled":true,"live":true,"timers":[{"id":"a","name":"Start","state":"running","dir":"down","value":65,"level":"ok"}]}"""
        assertEquals(listOf(Tone.QUIET), tones(shown(Feed("timers"), timers, link = Heard.Link.LOST)))
    }

    @Test
    fun `a stage timer says that a restart cleared it, until it is set again`() {
        val cleared = Part.Words("Relay restarted and cleared the clock.", Tone.WARN)
        fun set(run: String) = """{"type":"stage","kind":"down","label":"Talk","running":false,"held":60,"total":60,"warn":30,"alert":10,"run":"$run"}"""
        fun unset(run: String) = """{"type":"stage","kind":"down","label":"","running":false,"held":0,"total":0,"warn":30,"alert":10,"run":"$run"}"""
        fun says(vararg messages: String): Boolean {
            val heard = Heard()
            messages.forEach { heard.read(Json.read(it), 100.0) }
            return cleared in face(Feed("stage"), heard, Around(), 100.0).parts
        }
        assertTrue(says(set("a"), unset("b")))
        assertTrue("until someone sets one", says(set("a"), unset("b"), unset("b")))
        assertFalse(says(set("a"), unset("b"), set("b")))
        assertFalse("cleared by an operator", says(set("a"), unset("a")))
        assertFalse("there was nothing to clear", says(unset("a"), unset("b")))
        assertFalse("just opened", says(unset("a")))
    }

    @Test
    fun `ProPresenter timers`() {
        val message = """{"type":"pptimers","enabled":true,"live":true,"amber_s":60,"red_s":10,"timers":[{"id":"a","name":"Start","state":"running","dir":"down","value":65,"level":"ok"},{"id":"b","name":"Held","state":"stopped","dir":"down","value":5,"level":"ok"}]}"""
        val now = shown(Feed("timers"), message, after = 5.0)
        assertEquals(listOf("1:00", "0:05"), bigs(now))
        assertEquals("it crossed the limit between two messages", listOf(Tone.WARN, Tone.QUIET), tones(now))
        assertEquals(listOf("Start", "Held · Stopped"), words(now))
        assertEquals(listOf("Relay is offline or this device is not connected"), words(shown(Feed("timers"), message, after = 41.0, link = Heard.Link.LOST)))
        assertEquals(listOf("ProPresenter is not answering"), words(shown(Feed("timers"), """{"type":"pptimers","enabled":true,"live":false,"timers":[]}""")))
    }

    // ---------------------------------------------------------------- the service
    private val service = """
        {"type":"service","followed":true,"name":"Sunday","plan":{"id":"1"},"reachable":true,"current_item":"b","next_item":"c","item_left_s":20,"service_over_s":100,
         "controller":"Sam","relay_controls":false,"items":[{"id":"a","title":"Before","type":"header","length":0},
         {"id":"b","title":"Song","type":"song","length":240,"key":"G","sequence":["Verse 1","Chorus"],"notes":[{"category":"Lights","content":"Dark"}]},{"id":"c","title":"Talk","type":"item","length":1800}]}"""

    @Test
    fun `the service plan`() {
        val feed = Feed("service", "service_type" to "7")
        val now = shown(feed, service, after = 5.0)
        assertEquals(listOf("0:15"), bigs(now))
        assertEquals("Service 1:40 behind · Sam is controlling", now.note)
        assertEquals("b", now.current)
        assertEquals(listOf("", "Key G · Verse 1, Chorus", "Next"), cells(now).map { it.sub })
        assertEquals(listOf("", "4:00", "30:00"), cells(now).map { it.value })
        assertEquals("Lights: Dark", cells(now)[1].more)
        assertEquals("it may only look", emptyList<Cell>(), now.actions)
        assertEquals("only what the item runs over is added", "Service 2:10 behind · Sam is controlling", shown(feed, service, after = 50.0).note)

        val around = Around(allowed = Allowed(Json.read("""{"mode":"both","key":"kk"}""")))
        assertEquals(listOf(Act.Service("take_control", "Take control from Sam?")), shown(feed, service, around).actions.map { it.act })
        val ours = service.replace("\"relay_controls\":false", "\"relay_controls\":true")
        assertEquals(listOf("Previous", "Next", "Release"), shown(feed, ours, around).actions.map { it.title })
        assertEquals(listOf("Relay does not follow this service"), words(shown(feed, """{"type":"service","followed":false}""")))
        assertEquals(listOf("The service is not shown on this display. Allow it for this display on Relay's Panels page."), words(face(feed, Heard(Heard.Link.REFUSED), Around(), 0.0)))

        val ticked = heard(service)
        ticked.read(Json.read("""{"type":"service_tick","updated_at":5}"""), 105.0)
        assertEquals("a tick does not start the count again", listOf("0:15"), bigs(face(feed, ticked, Around(), 105.0)))
    }

    // ---------------------------------------------------------------- the others
    @Test
    fun lyrics() {
        val song = shown(Feed("lyrics"), """{"type":"lyrics","enabled":true,"live":true,"song":true,"title":"Grace","part":"Verse 1","text":"One\nTwo","next":"Three\nFour"}""")
        assertEquals("Grace" to "Verse 1", song.title to song.note)
        assertEquals(listOf(Part.Words("One\nTwo", Tone.PLAIN), Part.Text("Next: Three Four", Tone.QUIET)), song.parts)
        assertEquals(listOf("No song on screen"), words(shown(Feed("lyrics"), """{"type":"lyrics","enabled":true,"live":false}""")))
    }

    @Test
    fun `alerts and buttons`() {
        val alerts = cells(shown(Feed("alert"), """{"type":"alerts","buttons":[{"id":"a","name":"Host","state":"on","from":"Booth"},{"id":"b","name":"Band","state":"seen","seen_on":"Wedge","reply":"Coming"},{"id":"c","name":"Kids","state":"idle"}]}"""))
        assertEquals(listOf("Calling from Booth. Tap to stop.", "Seen on Wedge: Coming", ""), alerts.map { it.sub })
        assertEquals(listOf("a", "b", "c").map(Act::Alert), alerts.map { it.act })

        val page = Feed("buttons", "page" to "ab")
        val message = """{"type":"buttons","title":"Lights","more":2,"buttons":[{"id":"1","label":"Red","colour":"red","on":true},{"id":"2","label":"Own","colour":"#102030"}]}"""
        assertEquals("not allowed", listOf(null, null), cells(shown(page, message)).map { it.act })
        val around = Around(allowed = Allowed(buttonKey = "kk"))
        val now = shown(page, message, around)
        assertEquals(listOf(Act.Button("ab", "1"), Act.Button("ab", "2")), cells(now).map { it.act })
        assertEquals(listOf(0xD64545, 0x102030), cells(now).map { it.fill })
        assertEquals("Lights" to "2 more are not shown", now.title to now.note)
        assertEquals("Too fast: try again", shown(page, message, around.copy(said = mapOf(page.id to "Too fast: try again"))).note)
    }

    @Test
    fun `a tally never guesses`() {
        val feed = Feed("tally", "camera" to 2)
        fun says(more: String) = shown(feed, """{"type":"tally","camera":2,"name":"Left",$more}""").let { bigs(it).first() to it.flood }
        assertEquals("ON AIR" to Tone.BAD, says(""""program":true,"preview":true,"active":true,"known":true"""))
        assertEquals("PREVIEW" to Tone.GOOD, says(""""program":false,"preview":true,"active":true,"known":true"""))
        assertEquals("STANDBY" to Tone.PLAIN, says(""""program":false,"preview":false,"active":true,"known":true"""))
        assertEquals("NO SWITCHER" to Tone.QUIET, says(""""program":true,"active":false,"known":true"""))
        assertEquals("NO SUCH CAMERA" to Tone.QUIET, says(""""program":false,"active":true,"known":false"""))
        val lost = shown(feed, """{"type":"tally","program":true,"active":true,"known":true}""", after = 17.0, link = Heard.Link.LOST)
        assertEquals("an old red light is not a red light", listOf("NO TALLY"), bigs(lost))
    }

    @Test
    fun desks() {
        val wall = shown(Feed("wall", "desk" to "dd"), """{"type":"desk","view":"wall","name":"FOH","connected":true,"scene":"Song 2","strips":[{"n":1,"name":"Kick","colour":"red","db":-3.25,"muted":false},{"n":2,"name":"Pad","colour":null,"db":null,"muted":null},{"n":3,"name":"Vox","db":-120,"muted":true}]}""")
        assertEquals("FOH" to "Song 2", wall.title to wall.note)
        assertEquals(listOf("Open", "Not known", "Muted"), cells(wall).map { it.sub })
        assertEquals(listOf("1 · -3.3 dB", "2", "3 · -∞ dB"), cells(wall).map { it.value })
        val mics = shown(Feed("mics"), """{"type":"desk","view":"mics","connected":false,"tiles":[{"n":4,"who":"Ana","role":"Lead","muted":true}]}""")
        assertEquals(listOf("Ana" to "Lead · Muted"), cells(mics).map { it.title to it.sub })
        assertEquals("The sound desk does not answer", mics.note)
    }

    @Test
    fun `sound is coloured only when it is SPL`() {
        val message = """{"type":"status","sound":{"state":"ok","sources":{"m1":{"label":"Room","state":"ok","kind":"room","calibrated":true,"a_slow":92.4,"leq_a":88,"warn_db":90,"limit_db":95,"bands":[20,70,120]},"m2":{"label":"Mix","state":"ok","kind":"mix","calibrated":true,"a_slow":99,"limit_db":95}}}}"""
        val room = shown(Feed("sound"), message)
        assertEquals(listOf("92 dB") to listOf(Tone.WARN), bigs(room) to tones(room))
        assertTrue(Part.Bars(listOf(0.0, 0.5, 1.0)) in room.parts)
        assertEquals(listOf(Act.NextMeter), room.actions.map { it.act })
        val mix = shown(Feed("sound"), message, Around(meter = 1))
        assertEquals("Mix" to "Mix level, not room SPL", mix.title to mix.note)
        assertEquals(listOf(Tone.PLAIN), tones(mix))
        assertEquals("Room", shown(Feed("sound"), message, Around(meter = 2)).title)
        assertEquals(listOf("No sound meter is on. Turn one on in Relay."), words(shown(Feed("sound"), """{"type":"status"}""")))
    }

    @Test
    fun status() {
        val now = shown(Feed("status"), """
            {"type":"status","running":true,"started_at":900,"server_time":1000,"input":{"state":"ok","dbfs":-18.2},"languages":["Spanish"],"viewers":12,"on_air":true,
             "streams":[{"label":"YouTube","on_air":true,"live_since":880,"health":"warn","viewers":142},{"label":"Other","on_air":null,"health":"idle"}],
             "recording":{"since":940},"desk":{"scene":"","mics":[{"name":"Ana","muted":null}]}}""", after = 10.0)
        assertEquals(listOf("ON AIR"), bigs(now))
        assertEquals(listOf("YouTube: live 2:10", "Other: not known", "Recording: 1:10", "Captions: on 1:50", "Audio input: OK", "Languages: 1", "Caption viewers: 12", "Ana: Not known"),
            cells(now).map { "${it.title}: ${it.value}" })
        assertEquals("needs a look · 142 watching", cells(now)[0].sub)
        assertEquals(listOf("NOT WATCHED"), bigs(shown(Feed("status"), """{"type":"status","running":false,"streams":[],"on_air":null}""")))
    }

    // ---------------------------------------------------------------- parent paging
    @Test
    fun `the paging code is the one Relay shows`() {
        // The panel firmware's own example (`paging_format.h`).
        assertEquals("aa".repeat(32) + ":k", pairingWords("AA:".repeat(31) + "AA", "k"))
        assertEquals("A146 AAA4 616B B2F6", pairingCode("a146aaa4616bb2f6ffff"))
    }

    @Test
    fun `paging shows the room`() {
        val state = Json.read("""{"state":"ok","room":"Nursery","note":"","more":0,"kids":[{"id":"1","name":"Ada","code":"A1","page":"p"},{"id":"2","name":"Ben","code":"B2","page":""}],"pages":[{"id":"p","code":"A1","status":"pending"}]}""")
        val now = face(Feed("paging"), Heard(), Around(paging = Paging(Paging.Phase.OK, state = state)), 0.0)
        assertEquals("Nursery", now.title)
        assertEquals(listOf("Ada", "Ada", "Ben"), cells(now).map { it.title })
        assertEquals(listOf(Act.Arrived("p"), null, Act.Page("2")), cells(now).map { it.act })
        assertEquals("Not on screen yet", cells(now)[0].sub)
        assertEquals(listOf(Act.PairAgain), face(Feed("paging"), Heard(), Around(paging = Paging(Paging.Phase.CHANGED)), 0.0).actions.map { it.act })
    }

    // ---------------------------------------------------------------- alerts to this display
    @Test
    fun notices() {
        var list = readNotice(emptyList(), Json.read("""{"type":"alert","id":"1","from":"Booth","to":"Host","ends_in_s":30}"""), 100.0)
        assertEquals(Notice("1", true, "Host", "Booth", Notice.Level.URGENT, false, 135.0), list.first())
        list = readNotice(list, Json.read("""{"type":"message","id":"1","text":"Hello","banner":true,"level":"attention"}"""), 100.0)
        assertEquals(listOf(Notice.Level.URGENT, Notice.Level.ATTENTION), list.map { it.level })
        list = readNotice(list, Json.read("""{"type":"alert_end","id":"1"}"""), 100.0)
        assertEquals("a message with an alert's id stays", listOf("Hello"), list.map { it.text })
        assertEquals(emptyList<Notice>(), readNotice(list, Json.read("""{"type":"message_end","id":"1"}"""), 100.0))
        for (level in listOf(Notice.Level.ATTENTION, Notice.Level.URGENT)) {
            val looks = (0..<100).map { isFlashed(level, it / 10.0) }
            assertEquals("one flash a second", 10, looks.zipWithNext().count { (a, b) -> !a && b })
        }
        assertFalse(isFlashed(Notice.Level.INFO, 0.6))
    }

    @Test
    fun `the lock`() {
        assertEquals(60.0, Lock(Json.read("""{"lock":true,"pin":"2468","unlock_s":60}""")).openFor, 0.0)
        assertEquals("what is no PIN opens nothing", "", Lock(Json.read("""{"lock":true,"pin":"x"}""")).pin)
        assertFalse(Lock(Json.read("{}")).locked)
    }

    @Test
    fun `how a press went`() {
        assertEquals("", pressWords(200, ""))
        assertEquals("Too fast: try again", pressWords(429, "too_fast"))
        assertEquals("Relay did not answer", pressWords(0, ""))
        assertEquals("Relay's own words are not shown", "Nothing answered", pressWords(502, "whatever it says"))
    }

    // ---------------------------------------------------------------- talking
    @Test
    fun `talk is cut into pieces Relay takes`() {
        assertArrayEquals(shortArrayOf(0, 200), toLane(shortArrayOf(0, 100, 200, 0), 48_000))
        assertArrayEquals(shortArrayOf(1, 2), toLane(shortArrayOf(1, 2), 24_000))
        assertEquals(240, toLane(ShortArray(441) { 7 }, 44_100).size)
        val queue = TalkQueue()
        queue.hear(ShortArray(2399) { 1 })
        assertNull(queue.next())
        queue.hear(ShortArray(8000) { 1 })
        assertEquals("9600 bytes, the most one request may hold", 4800, queue.next()?.pcm?.size)
        queue.letGo()
        queue.hear(shortArrayOf(1))
        fun next() = queue.next()?.let { Triple(it.seq, it.pcm.size, it.end) }
        assertEquals(Triple(1, 4800, false), next())
        assertEquals(Triple(2, 799, true), next())
        assertNull(talkWords(200, ""))
        assertEquals("Stopped at 30 seconds", talkWords(409, "too_long"))
    }

    // ---------------------------------------------------------------- the wire
    @Test
    fun `events are read in pieces`() {
        val reader = EventReader()
        assertEquals(listOf(1), reader.read("id: 12\ndata: {\"a\":1}\n\n: still here\n\nda".toByteArray()).map { it["a"].int })
        assertEquals("12", reader.last)
        // A line separator inside a text ends no line.
        assertEquals(listOf("x\u2028y"), reader.read("ta: {\"a\":\"x\u2028y\"}\n".toByteArray()).map { it["a"].text })
        assertEquals(0, reader.read("data: nonsense\n".toByteArray()).size)
    }

    @Test
    fun `pictures are read in pieces`() {
        val reader = PictureReader()
        val part = "--relay\r\nContent-Type: image/jpeg\r\nContent-Length: 5\r\n\r\n"
        fun read(text: String) = reader.read(text.toByteArray()).map { it.toString(Charsets.UTF_8) }
        assertEquals(emptyList<String>(), read(part + "ab"))
        assertEquals(listOf("abcde", "12345"), read("cde\r\n" + part + "12345\r\n--re"))
        assertEquals(listOf("67890"), read("lay\r\nContent-Length: nine\r\n\r\n" + part + "67890"))
    }

    @Test
    fun `feeds fill the screen`() {
        fun share(count: Int, width: Double, height: Double) = arrange(count, width, height, 300.0, 220.0)
        assertEquals(1 to 800.0, share(1, 390.0, 800.0))
        assertEquals("one above the other on a phone", 1 to 400.0, share(2, 390.0, 800.0))
        assertEquals("side by side on a tablet", 2 to 720.0, share(2, 1280.0, 720.0))
        assertEquals("on a squarer one too", 2 to 820.0, share(2, 1180.0, 820.0))
        assertEquals("not when it is held upright", 1 to 590.0, share(2, 820.0, 1180.0))
        assertEquals(2 to 540.0, share(4, 1920.0, 1080.0))
        assertEquals("and scrolls when there are many", 1 to 220.0, share(8, 390.0, 800.0))
    }

    @Test
    fun `a check-in fits Relay`() {
        val long = (0..<9).map { Feed("wall", "desk" to "a".repeat(16), "page" to it, "at" to JSONArray(listOf(0, 0, 10, 10))) }
        val body = checkIn("a".repeat(32), "é".repeat(90), "1.0.0", long, 3, 12.7, 4.2)
        assertEquals(4, body.getJSONArray("feeds").length())
        assertTrue(JSONObject(body.toString()).toString().toByteArray().size < 2048)
        assertEquals(listOf(12, 4, 3), listOf("uptime_s", "idle_s", "feed_rev").map(body::getInt))
    }

    @Test
    fun `a tone is as long as its notes`() {
        assertEquals(3 * (3840 + 1440), Tune.URGENT.pcm.size)
        assertNull(Tune.of(Notice.Level.INFO))
    }
}
