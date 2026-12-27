@testable import RelaySignage
import XCTest

/// What a live display makes of Relay's messages. `LiveTest.kt` in the Android app checks the same things.
final class LiveTests: XCTestCase {
    private func heard(_ message: String, link: Heard.Link = .open) -> Heard {
        var out = Heard()
        out.read(Json(text: message), now: 100)
        out.link = link
        return out
    }

    private func shown(_ feed: Feed, _ message: String, _ around: Around = Around(), after: Double = 0, link: Heard.Link = .open) -> Face {
        face(feed, heard(message, link: link), around, now: 100 + after)
    }

    private func bigs(_ face: Face) -> [String] { face.parts.compactMap { if case .big(let text, _) = $0 { text } else { nil } } }

    private func tones(_ face: Face) -> [Tone] { face.parts.compactMap { if case .big(_, let tone) = $0 { tone } else { nil } } }

    private func cells(_ face: Face) -> [Cell] {
        face.parts.flatMap { part -> [Cell] in
            switch part {
            case .rows(let cells), .tiles(let cells): cells
            default: []
            }
        }
    }

    private func words(_ face: Face) -> [String] { face.parts.compactMap { if case .text(let text, _) = $0 { text } else { nil } } }

    // MARK: - feeds

    func testFeedsAreKeptAsTheyCame() {
        let sent = Json(text: #"[{"stream":"translation","lang":"SPANISH","at":[0,0,6,6]},{"stream":"wall","desk":"aa","page":1},{"stream":"wall","desk":"aa","page":2},{"nothing":1},{"stream":"new thing"}]"#)
        let feeds = readFeeds(sent)
        XCTAssertEqual(feeds.map(\.stream), ["translation", "wall", "new thing"], "a desk is one feed here")
        XCTAssertEqual(feeds[0].raw, sent.list[0], "with the place it has on a panel, which this app does not use")
        XCTAssertEqual(feeds[0].query, "stream=translation&lang=SPANISH")
        XCTAssertEqual(feeds[1].query, "stream=desk&view=wall&desk=aa&page=1&whole=1")
        XCTAssertNil(feeds[2].query)
        XCTAssertEqual(words(face(feeds[2], Heard(), Around(), now: 0)), ["This app cannot show this feed. Update the app."])
        XCTAssertEqual(Feed("translation", ["lang": "A&b=c"]).query, "stream=translation&lang=A%26b%3Dc")
    }

    func testChoicesAreWhatRelayOffers() {
        let offers = Json(text: """
            {"source":{"label":"English","iso":"en"},"live":[{"target":"ARABIC","label":"Arabic","iso":"ar"}],"service":[{"service_type":"7","label":"Sunday"}],
             "propresenter":{"lyrics":true,"timers":false},"status":true,"clock":true,"stage":true,"buttons":true,"button_pages":[{"page":"ab","name":"Lights"}],
             "tally":[{"n":2,"name":"Left"}],"signage":[{"screen":1,"name":"Lobby"}],"video":[{"video":3,"name":"Stage"}],
             "desks":[{"ref":"dd","name":"FOH","pages":4}],"talk":[{"lane":"l1","name":"Band"}],"paging":{"port":8443}}
            """)
        var allowed = Allowed()
        func titles() -> [[String]] { choices(offers, allowed, canTalk: false).map { $0.feeds.map { title($0, offers) } } }
        XCTAssertEqual(titles(), [["English", "Arabic"], ["Lyrics", "Stage timer", "Clock"], ["Lobby", "Stage"], ["Sound level", "Microphones", "FOH"],
                                  ["Alerts", "Status", "Buttons", "Lights", "Left", "Parent paging"]])
        allowed = Allowed(Json(text: #"{"mode":"show","key":"kk","talk_key":"tt"}"#))
        XCTAssertNil(allowed.controlKey, "showing the service is not running it")
        XCTAssertEqual(titles()[1].first, "Sunday")
        XCTAssertTrue(choices(offers, allowed, canTalk: true).last!.feeds.contains { title($0, offers) == "Band" })
        XCTAssertEqual(choices(Json(nil), Allowed(), canTalk: true).flatMap(\.feeds).map(\.stream), ["transcription", "alert"])
    }

    func testALanguageThatIsNotLiveFallsBack() {
        let spanish = Feed("translation", ["lang": "SPANISH"]), arabic = Feed("translation", ["lang": "ARABIC"])
        let offers = Json(text: #"{"source":{"iso":"en"},"live":[{"target":"ARABIC","label":"Arabic","iso":"ar"}]}"#)
        XCTAssertEqual(resolved(spanish, Json(nil)).feed, spanish, "before Relay said what is live, the choice is tried")
        XCTAssertEqual(resolved(spanish, offers).feed, .transcription)
        XCTAssertEqual(resolved(spanish, offers).note, "Spanish is not live")
        XCTAssertEqual(resolved(arabic, offers).feed, arabic)
        XCTAssertTrue(isRightToLeft(arabic, offers))
        XCTAssertFalse(isRightToLeft(.transcription, offers))
        XCTAssertFalse(shown(spanish, #"{"type":"snapshot","lines":[],"open":""}"#, Around(offers: offers)).rightToLeft)
    }

    // MARK: - captions

    func testCaptionsShowWordsAsTheyAreSaid() {
        var captions = Captions()
        func read(_ text: String) { captions.read(Json(text: text)) }
        read(#"{"type":"snapshot","lines":[{"seq":1,"text":"One."}],"open":"Tw"}"#)
        read(#"{"seq":2,"delta":"o","final":false}"#)
        XCTAssertEqual(captions.open, "Two")
        read(#"{"seq":2,"delta":"x","text":"Two and","final":false}"#)
        XCTAssertEqual(captions.open, "Two and", "the whole line wins over a piece")
        read(#"{"seq":2,"text":"Two.","final":true}"#)
        read(#"{"seq":2,"text":"Two.","final":true}"#)
        XCTAssertEqual(captions.lines.map(\.text), ["One.", "Two."], "a line that comes twice is there once")
        XCTAssertEqual(captions.open, "")
        for n in 3...600 { read(#"{"seq":\#(n),"text":"x","final":true}"#) }
        XCTAssertEqual(captions.lines.count, 500)
    }

    // MARK: - time

    func testTimesAreWritten() {
        XCTAssertEqual([65, 3725, -5, -0.4, 0].map(span), ["1:05", "1:02:05", "-0:05", "0:00", "0:00"])
        XCTAssertEqual(wholeSeconds(0.2, down: true), 1, "not over until it is")
        XCTAssertEqual(wholeSeconds(59.9, down: false), 59)
        XCTAssertEqual(timeOfDay(1_700_000_000, offset: -18_000, hour24: false), "5:13:20 PM")
        XCTAssertEqual(timeOfDay(1_700_000_000, offset: 0, hour24: true), "22:13:20")
        XCTAssertEqual(timeOfDay(0, offset: 0, hour24: false), "12:00:00 AM")
    }

    func testClockCountsOnFromRelaysTime() {
        let at = shown(Feed("clock"), #"{"type":"clock","utc_offset_s":0,"server_time":1700000000,"next":{"name":"Late","starts_at":1700000100},"speaker":{"title":"Sermon","left_s":125},"amber_s":120,"red_s":30}"#,
                       Around(hour24: true), after: 10)
        XCTAssertEqual(bigs(at), ["22:13:30", "1:55"])
        XCTAssertEqual(tones(at)[1], .warn)
        XCTAssertEqual(cells(at).map(\.value), ["in 1:30"])
    }

    func testStageTimer() {
        let stage = Feed("stage")
        let running = shown(stage, #"{"type":"stage","kind":"down","label":"Talk","running":true,"at":1060,"server_time":1000,"total":60,"warn":30,"alert":10}"#, after: 55)
        XCTAssertEqual(bigs(running), ["0:05"])
        XCTAssertEqual(tones(running), [.bad])
        XCTAssertEqual(words(running), ["Talk"])
        let over = shown(stage, #"{"type":"stage","kind":"down","label":"Talk","running":true,"at":1060,"server_time":1000,"total":60,"warn":30,"alert":10}"#, after: 65)
        XCTAssertEqual(bigs(over), ["-0:05"])
        let idle = shown(stage, #"{"type":"stage","kind":"down","label":"","running":false,"held":0,"total":0,"warn":30,"alert":10}"#)
        XCTAssertEqual(tones(idle), [.quiet], "no timer set is not a timer that ran out")
        let message = #"{"type":"stage","kind":"up","label":"Up","running":false,"held":61,"total":0,"server_time":1000,"message":{"text":"Wrap up","until":1010}}"#
        XCTAssertTrue(shown(stage, message).parts.contains(.words("Wrap up", .warn)))
        XCTAssertFalse(shown(stage, message, after: 11).parts.contains(.words("Wrap up", .warn)))
    }

    func testProPresenterTimers() {
        let message = #"{"type":"pptimers","enabled":true,"live":true,"amber_s":60,"red_s":10,"timers":[{"id":"a","name":"Start","state":"running","dir":"down","value":65,"level":"ok"},{"id":"b","name":"Held","state":"stopped","dir":"down","value":5,"level":"ok"}]}"#
        let now = shown(Feed("timers"), message, after: 5)
        XCTAssertEqual(bigs(now), ["1:00", "0:05"])
        XCTAssertEqual(tones(now), [.warn, .quiet], "it crossed the limit between two messages")
        XCTAssertEqual(words(now), ["Start", "Held · Stopped"])
        XCTAssertEqual(words(shown(Feed("timers"), message, after: 41, link: .lost)), ["Relay is offline or this device is not connected"])
        XCTAssertEqual(words(shown(Feed("timers"), #"{"type":"pptimers","enabled":true,"live":false,"timers":[]}"#)), ["ProPresenter is not answering"])
    }

    // MARK: - the service

    private let service = """
        {"type":"service","followed":true,"name":"Sunday","plan":{"id":"1"},"reachable":true,"current_item":"b","next_item":"c","item_left_s":20,"service_over_s":100,
         "controller":"Sam","relay_controls":false,"items":[{"id":"a","title":"Before","type":"header","length":0},
         {"id":"b","title":"Song","type":"song","length":240,"key":"G","sequence":["Verse 1","Chorus"],"notes":[{"category":"Lights","content":"Dark"}]},{"id":"c","title":"Talk","type":"item","length":1800}]}
        """

    func testServicePlan() {
        let feed = Feed("service", ["service_type": "7"])
        let now = shown(feed, service, after: 5)
        XCTAssertEqual(bigs(now), ["0:15"])
        XCTAssertEqual(now.note, "Service 1:40 behind · Sam is controlling")
        XCTAssertEqual(now.current, "b")
        XCTAssertEqual(cells(now).map(\.sub), ["", "Key G · Verse 1, Chorus", "Next"])
        XCTAssertEqual(cells(now).map(\.value), ["", "4:00", "30:00"])
        XCTAssertEqual(cells(now)[1].more, "Lights: Dark")
        XCTAssertEqual(now.actions, [], "it may only look")
        XCTAssertEqual(shown(feed, service, after: 50).note, "Service 2:10 behind · Sam is controlling", "only what the item runs over is added")

        var around = Around()
        around.allowed = Allowed(Json(text: #"{"mode":"both","key":"kk"}"#))
        XCTAssertEqual(shown(feed, service, around).actions.map(\.act), [.service("take_control", ask: "Take control from Sam?")])
        let ours = service.replacingOccurrences(of: #""relay_controls":false"#, with: #""relay_controls":true"#)
        XCTAssertEqual(shown(feed, ours, around).actions.map(\.title), ["Previous", "Next", "Release"])
        XCTAssertEqual(words(shown(feed, #"{"type":"service","followed":false}"#)), ["Relay does not follow this service"])
        XCTAssertEqual(words(face(feed, Heard(link: .refused), Around(), now: 0)), ["The service is not shown on this display. Allow it for this display on Relay's Panels page."])

        var ticked = heard(service)
        ticked.read(Json(text: #"{"type":"service_tick","updated_at":5}"#), now: 105)
        XCTAssertEqual(bigs(face(feed, ticked, Around(), now: 105)), ["0:15"], "a tick does not start the count again")
    }

    // MARK: - the others

    func testLyrics() {
        let song = shown(Feed("lyrics"), #"{"type":"lyrics","enabled":true,"live":true,"song":true,"title":"Grace","part":"Verse 1","text":"One\nTwo","next":"Three\nFour"}"#)
        XCTAssertEqual([song.title, song.note], ["Grace", "Verse 1"])
        XCTAssertEqual(song.parts, [.words("One\nTwo", .plain), .text("Next: Three Four", .quiet)])
        XCTAssertEqual(words(shown(Feed("lyrics"), #"{"type":"lyrics","enabled":true,"live":false}"#)), ["No song on screen"])
    }

    func testAlertsAndButtons() {
        let alerts = cells(shown(Feed("alert"), #"{"type":"alerts","buttons":[{"id":"a","name":"Host","state":"on","from":"Booth"},{"id":"b","name":"Band","state":"seen","seen_on":"Wedge","reply":"Coming"},{"id":"c","name":"Kids","state":"idle"}]}"#))
        XCTAssertEqual(alerts.map(\.sub), ["Calling from Booth. Tap to stop.", "Seen on Wedge: Coming", ""])
        XCTAssertEqual(alerts.map(\.act), [.alert("a"), .alert("b"), .alert("c")])

        let page = Feed("buttons", ["page": "ab"]), message = ##"{"type":"buttons","title":"Lights","more":2,"buttons":[{"id":"1","label":"Red","colour":"red","on":true},{"id":"2","label":"Own","colour":"#102030"}]}"##
        XCTAssertEqual(cells(shown(page, message)).map(\.act), [nil, nil], "not allowed")
        var around = Around()
        around.allowed.buttonKey = "kk"
        let now = shown(page, message, around)
        XCTAssertEqual(cells(now).map(\.act), [.button(page: "ab", id: "1"), .button(page: "ab", id: "2")])
        XCTAssertEqual(cells(now).map(\.fill), [0xD64545, 0x102030])
        XCTAssertEqual([now.title, now.note], ["Lights", "2 more are not shown"])
        around.said[page.id] = "Too fast: try again"
        XCTAssertEqual(shown(page, message, around).note, "Too fast: try again")
    }

    func testTallyNeverGuesses() {
        let feed = Feed("tally", ["camera": 2])
        func says(_ more: String) -> (String?, Tone?) {
            let now = shown(feed, #"{"type":"tally","camera":2,"name":"Left",\#(more)}"#)
            return (bigs(now).first, now.flood)
        }
        XCTAssertTrue(says(#""program":true,"preview":true,"active":true,"known":true"#) == ("ON AIR", .bad))
        XCTAssertTrue(says(#""program":false,"preview":true,"active":true,"known":true"#) == ("PREVIEW", .good))
        XCTAssertTrue(says(#""program":false,"preview":false,"active":true,"known":true"#) == ("STANDBY", .plain))
        XCTAssertTrue(says(#""program":true,"active":false,"known":true"#) == ("NO SWITCHER", .quiet))
        XCTAssertTrue(says(#""program":false,"active":true,"known":false"#) == ("NO SUCH CAMERA", .quiet))
        let lost = shown(feed, #"{"type":"tally","program":true,"active":true,"known":true}"#, after: 17, link: .lost)
        XCTAssertEqual(bigs(lost), ["NO TALLY"], "an old red light is not a red light")
    }

    func testDesks() {
        let wall = shown(Feed("wall", ["desk": "dd"]), #"{"type":"desk","view":"wall","name":"FOH","connected":true,"scene":"Song 2","strips":[{"n":1,"name":"Kick","colour":"red","db":-3.25,"muted":false},{"n":2,"name":"Pad","colour":null,"db":null,"muted":null},{"n":3,"name":"Vox","db":-120,"muted":true}]}"#)
        XCTAssertEqual([wall.title, wall.note], ["FOH", "Song 2"])
        XCTAssertEqual(cells(wall).map(\.sub), ["Open", "Not known", "Muted"])
        XCTAssertEqual(cells(wall).map(\.value), ["1 · -3.2 dB", "2", "3 · -∞ dB"])
        let mics = shown(Feed("mics"), #"{"type":"desk","view":"mics","connected":false,"tiles":[{"n":4,"who":"Ana","role":"Lead","muted":true}]}"#)
        XCTAssertEqual(cells(mics).map(\.title), ["Ana"])
        XCTAssertEqual(cells(mics).map(\.sub), ["Lead · Muted"])
        XCTAssertEqual(mics.note, "The sound desk does not answer")
    }

    func testSoundIsColouredOnlyWhenItIsSpl() {
        let message = #"{"type":"status","sound":{"state":"ok","sources":{"m1":{"label":"Room","state":"ok","kind":"room","calibrated":true,"a_slow":92.4,"leq_a":88,"warn_db":90,"limit_db":95,"bands":[20,70,120]},"m2":{"label":"Mix","state":"ok","kind":"mix","calibrated":true,"a_slow":99,"limit_db":95}}}}"#
        var around = Around()
        let room = shown(Feed("sound"), message, around)
        XCTAssertEqual(bigs(room), ["92 dB"])
        XCTAssertEqual(tones(room), [.warn])
        XCTAssertTrue(room.parts.contains(.bars([0, 0.5, 1])))
        XCTAssertEqual(room.actions.map(\.act), [.nextMeter])
        around.meter = 1
        let mix = shown(Feed("sound"), message, around)
        XCTAssertEqual([mix.title, mix.note], ["Mix", "Mix level, not room SPL"])
        XCTAssertEqual(tones(mix), [.plain])
        around.meter = 2
        XCTAssertEqual(shown(Feed("sound"), message, around).title, "Room")
        XCTAssertEqual(words(shown(Feed("sound"), #"{"type":"status"}"#)), ["No sound meter is on. Turn one on in Relay."])
    }

    func testStatus() {
        let message = """
            {"type":"status","running":true,"started_at":900,"server_time":1000,"input":{"state":"ok","dbfs":-18.2},"languages":["Spanish"],"viewers":12,"on_air":true,
             "streams":[{"label":"YouTube","on_air":true,"live_since":880,"health":"warn","viewers":142},{"label":"Other","on_air":null,"health":"idle"}],
             "recording":{"since":940},"desk":{"scene":"","mics":[{"name":"Ana","muted":null}]}}
            """
        let now = shown(Feed("status"), message, after: 10)
        XCTAssertEqual(bigs(now), ["ON AIR"])
        XCTAssertEqual(cells(now).map { "\($0.title): \($0.value)" }, ["YouTube: live 2:10", "Other: not known", "Recording: 1:10", "Captions: on 1:50", "Audio input: OK", "Languages: 1",
                                                                      "Caption viewers: 12", "Ana: Not known"])
        XCTAssertEqual(cells(now)[0].sub, "needs a look · 142 watching")
        XCTAssertEqual(bigs(shown(Feed("status"), #"{"type":"status","running":false,"streams":[],"on_air":null}"#)), ["NOT WATCHED"])
    }

    // MARK: - parent paging

    func testPagingCodeIsTheOneRelayShows() {
        // The panel firmware's own example (`paging_format.h`).
        XCTAssertEqual(pairingWords(certificate: String(repeating: "AA:", count: 31) + "AA", key: "k"), String(repeating: "aa", count: 32) + ":k")
        XCTAssertEqual(pairingCode("a146aaa4616bb2f6ffff"), "A146 AAA4 616B B2F6")
    }

    func testPagingShowsTheRoom() {
        var around = Around()
        around.paging = Paging(phase: .ok, state: Json(text: #"{"state":"ok","room":"Nursery","note":"","more":0,"kids":[{"id":"1","name":"Ada","code":"A1","page":"p"},{"id":"2","name":"Ben","code":"B2","page":""}],"pages":[{"id":"p","code":"A1","status":"pending"}]}"#))
        let now = face(Feed("paging"), Heard(), around, now: 0)
        XCTAssertEqual(now.title, "Nursery")
        XCTAssertEqual(cells(now).map(\.title), ["Ada", "Ada", "Ben"])
        XCTAssertEqual(cells(now).map(\.act), [.arrived(page: "p"), nil, .page(kid: "2")])
        XCTAssertEqual(cells(now)[0].sub, "Not on screen yet")
        around.paging = Paging(phase: .changed)
        XCTAssertEqual(face(Feed("paging"), Heard(), around, now: 0).actions.map(\.act), [.pairAgain])
    }

    // MARK: - alerts to this display

    func testNotices() {
        var list = readNotice([], Json(text: #"{"type":"alert","id":"1","from":"Booth","to":"Host","ends_in_s":30}"#), now: 100)
        XCTAssertEqual(list.first, Notice(id: "1", isAlert: true, text: "Host", from: "Booth", level: .urgent, banner: false, until: 135))
        list = readNotice(list, Json(text: #"{"type":"message","id":"1","text":"Hello","banner":true,"level":"attention"}"#), now: 100)
        XCTAssertEqual(list.map(\.level), [.urgent, .attention])
        list = readNotice(list, Json(text: #"{"type":"alert_end","id":"1"}"#), now: 100)
        XCTAssertEqual(list.map(\.text), ["Hello"], "a message with an alert's id stays")
        XCTAssertEqual(readNotice(list, Json(text: #"{"type":"message_end","id":"1"}"#), now: 100), [])
        for level in [Notice.Level.attention, .urgent] {
            let looks = (0..<100).map { isFlashed(level, now: Double($0) / 10) }
            XCTAssertEqual(zip(looks, looks.dropFirst()).filter { !$0 && $1 }.count, 10, "one flash a second")
        }
        XCTAssertFalse(isFlashed(.info, now: 0.6))
    }

    func testLock() {
        XCTAssertEqual(Lock(Json(text: #"{"lock":true,"pin":"2468","unlock_s":60}"#)).openFor, 60)
        XCTAssertEqual(Lock(Json(text: #"{"lock":true,"pin":"x"}"#)).pin, "", "what is no PIN opens nothing")
        XCTAssertFalse(Lock(Json(text: "{}")).locked)
    }

    func testPressWords() {
        XCTAssertEqual(pressWords(status: 200, error: ""), "")
        XCTAssertEqual(pressWords(status: 429, error: "too_fast"), "Too fast: try again")
        XCTAssertEqual(pressWords(status: 0, error: ""), "Relay did not answer")
        XCTAssertEqual(pressWords(status: 502, error: "whatever it says"), "Nothing answered", "Relay's own words are not shown")
    }

    // MARK: - talking

    func testTalkIsCutIntoPiecesRelayTakes() {
        XCTAssertEqual(toLane([0, 0, 100, 300, 200, 200, 0, 0], rate: 48_000, channels: 2), [0, 200])
        XCTAssertEqual(toLane([1, 2], rate: 24_000, channels: 1), [1, 2])
        XCTAssertEqual(toLane([Int16](repeating: 7, count: 441), rate: 44_100, channels: 1).count, 240)
        var queue = TalkQueue()
        queue.hear([Int16](repeating: 1, count: 2399))
        XCTAssertNil(queue.next())
        queue.hear([Int16](repeating: 1, count: 8000))
        XCTAssertEqual(queue.next()?.pcm.count, 4800, "9600 bytes, the most one request may hold")
        queue.letGo()
        queue.hear([1])
        XCTAssertEqual(queue.next(), .init(seq: 1, pcm: [Int16](repeating: 1, count: 4800), end: false))
        XCTAssertEqual(queue.next(), .init(seq: 2, pcm: [Int16](repeating: 1, count: 799), end: true))
        XCTAssertNil(talkWords(status: 200, error: ""))
        XCTAssertEqual(talkWords(status: 409, error: "too_long"), "Stopped at 30 seconds")
    }

    // MARK: - the wire

    func testEventsAreReadInPieces() {
        var reader = EventReader()
        XCTAssertEqual(reader.read(Data("id: 12\ndata: {\"a\":1}\n\n: still here\n\nda".utf8)).map { $0["a"].number }, [1])
        XCTAssertEqual(reader.last, "12")
        // A line separator inside a text ends no line.
        XCTAssertEqual(reader.read(Data("ta: {\"a\":\"x\u{2028}y\"}\n".utf8)).map { $0["a"].text }, ["x\u{2028}y"])
        XCTAssertEqual(reader.read(Data("data: nonsense\n".utf8)).count, 0)
    }

    func testPicturesAreReadInPieces() {
        var reader = PictureReader()
        let part = Data("--relay\r\nContent-Type: image/jpeg\r\nContent-Length: 5\r\n\r\n".utf8)
        XCTAssertEqual(reader.read(part + Data("ab".utf8)), [])
        XCTAssertEqual(reader.read(Data("cde\r\n".utf8) + part + Data("12345\r\n--re".utf8)), [Data("abcde".utf8), Data("12345".utf8)])
        XCTAssertEqual(reader.read(Data("lay\r\nContent-Length: nine\r\n\r\n".utf8) + part + Data("67890".utf8)), [Data("67890".utf8)])
    }

    func testFeedsFillTheScreen() {
        let least = (width: 300.0, height: 220.0)
        XCTAssertTrue(arrange(1, width: 390, height: 800, least: least) == (1, 800))
        XCTAssertTrue(arrange(2, width: 390, height: 800, least: least) == (1, 400), "one above the other on a phone")
        XCTAssertTrue(arrange(2, width: 1280, height: 720, least: least) == (2, 720), "side by side on a tablet")
        XCTAssertTrue(arrange(2, width: 1180, height: 820, least: least) == (2, 820), "on a squarer one too")
        XCTAssertTrue(arrange(2, width: 820, height: 1180, least: least) == (1, 590), "not when it is held upright")
        XCTAssertTrue(arrange(4, width: 1920, height: 1080, least: least) == (2, 540))
        XCTAssertTrue(arrange(8, width: 390, height: 800, least: least) == (1, 220), "and scrolls when there are many")
    }

    func testCheckInFitsRelay() throws {
        let long = (0..<9).map { Feed("wall", ["desk": String(repeating: "a", count: 16), "page": $0, "at": [0, 0, 10, 10]]) }
        let body = checkIn(id: String(repeating: "a", count: 32), name: String(repeating: "é", count: 90), version: "1.0.0", feeds: long, rev: 3, uptime: 12.7, idle: 4.2)
        XCTAssertEqual((body["feeds"] as? [Any])?.count, 4)
        XCTAssertLessThan(try JSONSerialization.data(withJSONObject: body).count, 2048)
        XCTAssertEqual([body["uptime_s"] as? Int, body["idle_s"] as? Int, body["feed_rev"] as? Int], [12, 4, 3])
    }

    func testToneIsASoundFile() {
        let wav = Tune.urgent.wav
        XCTAssertEqual(String(decoding: wav.prefix(4), as: UTF8.self), "RIFF")
        XCTAssertEqual(wav.count, 44 + 3 * (3840 + 1440) * 2)
        XCTAssertNil(Tune.of(.info))
    }
}
