import XCTest
@testable import RelaySignage

final class LogicTests: XCTestCase {
    func testAnAddressIsReadHoweverItIsWritten() {
        XCTAssertEqual(readAddress(" 192.168.1.20 "), Address(host: "192.168.1.20", port: 8090))
        XCTAssertEqual(readAddress("relay-booth.local:9000"), Address(host: "relay-booth.local", port: 9000))
        XCTAssertEqual(readAddress("http://10.0.0.5:8090/signage/lobby"), Address(host: "10.0.0.5", port: 8090))
        XCTAssertEqual(readAddress("[fe80::1]:8091")?.base, "http://[fe80::1]:8091")
        for bad in ["", "http://", "two words", "10.0.0.5:port", "10.0.0.5:0", "10.0.0.5:70000", "10.0.0.5:+80", "a..b", "fe80::1", "[x]",
                    "[fe80::1]x", "evil@host", "host?x"] {
            XCTAssertNil(readAddress(bad), bad)
        }
    }

    func testAProxyRequestIsForRelayHoweverItsAddressIsWritten() {
        XCTAssertTrue(Address(host: "Relay.local", port: 8090).isAt("relay.local", 8090))
        XCTAssertTrue(Address(host: "fe80:0::1", port: 8090).isAt("fe80::1", 8090))
        XCTAssertFalse(Address(host: "10.0.0.5", port: 8090).isAt("10.0.0.5", 8080))
        XCTAssertFalse(Address(host: "10.0.0.5", port: 8090).isAt("10.0.0.6", 8090))
    }

    func testAHelloSaysWhatToShowAndNothingElseIsBelieved() {
        func said(_ status: Int, _ body: String) -> Hello { readHello(status: status, body: Data(body.utf8)) }
        XCTAssertEqual(said(200, #"{"status":"waiting","code":"K7QPXM"}"#), .waiting(code: "K7QPXM"))
        XCTAssertEqual(said(200, #"{"status":"paired","name":"Lobby","path":"/signage/lobby-left"}"#), .paired(name: "Lobby", path: "/signage/lobby-left"))
        XCTAssertEqual(said(200, #"{"status":"paired","name":"Lobby","path":null}"#), .paired(name: "Lobby", path: nil))
        for path in ["//evil.example", "/signage/../admin", "/signage/_/device", "http://x/signage/a"] {
            XCTAssertEqual(said(200, #"{"status":"paired","path":"\#(path)"}"#), .paired(name: "", path: nil), path)
        }
        XCTAssertEqual(said(503, ""), .busy)
        XCTAssertEqual(said(421, "{}"), .wrongName)
        for (status, body) in [(404, "{}"), (200, "<html>"), (200, "{}"), (302, "")] { XCTAssertEqual(said(status, body), .noSignage) }
        XCTAssertEqual(spaced("K7QPXM"), "K7Q PXM")
    }

    func testTheFilesAScreenPlaysAreFoundOnceEach() {
        let a = String(repeating: "a", count: 64), b = String(repeating: "b", count: 64)
        let state = #"{"items":[{"url":"/signage/_/media/\#(a).mp4"},{"url":"\/signage\/_\/media\/\#(b).jpg"},{"url":"/signage/_/media/\#(a).mp4"},{"url":"https://example.com/x.jpg"}]}"#
        XCTAssertEqual(mediaIn(Data(state.utf8)), ["\(a).mp4", "\(b).jpg"])
        XCTAssertEqual(["\(a).mp4", "../\(a).mp4", "\(a).mp4/.."].map(isMediaName), [true, false, false])
    }

    func testAKeptStateCarriesOnByRelaysClock() throws {
        XCTAssertEqual(clockAhead(Data(#"{"server_time":50000}"#.utf8), now: 20_000), 30_000)
        XCTAssertNil(clockAhead(Data(#"{"gone":true}"#.utf8), now: 0))
        let later = stateNow(Data(#"{"server_time":50000,"items":[]}"#.utf8), ahead: 30_000, now: 90_000)
        XCTAssertEqual(Reel(later)?.serverTime, 120_000)
    }

    func testAStateIsNewWhenItsContentOrTheClockMovedNotWhenTimePassed() {
        let kept = Data(#"{"server_time":50000,"items":[1]}"#.utf8)
        XCTAssertTrue(sameState(kept, ahead: 100, Data(#"{"server_time":90000,"items":[1]}"#.utf8), ahead: 1_100))
        XCTAssertFalse(sameState(kept, ahead: 100, Data(#"{"server_time":90000,"items":[2]}"#.utf8), ahead: 100))
        XCTAssertFalse(sameState(kept, ahead: 100, Data(#"{"server_time":90000,"items":[1]}"#.utf8), ahead: 5_000))
        XCTAssertFalse(sameState(kept, ahead: nil, kept, ahead: 100))
    }

    func testRangesAreReadAsHttpMeansThem() {
        XCTAssertEqual(readRange("bytes=0-", size: 100), 0...99)
        XCTAssertEqual(readRange("bytes=10-19", size: 100), 10...19)
        XCTAssertEqual(readRange("bytes=90-500", size: 100), 90...99)
        XCTAssertEqual(readRange("bytes=-5", size: 100), 95...99)
        for none in [nil, "", "bytes=100-", "bytes=5-2", "bytes=0-1,4-5", "bytes=x-", "bytes=-0", "lines=1-2"] { XCTAssertNil(readRange(none, size: 100)) }
        XCTAssertNil(readRange("bytes=0-", size: 0))
    }

    func testTheLongestUnusedFilesGoFirstAndTheOnesPlayingStay() {
        let kept = [("playing", 50, 1.0), ("old", 30, 2.0), ("recent", 30, 9.0)].map { Kept(name: $0, size: $1, used: Date(timeIntervalSince1970: $2)) }
        func ask(_ need: Int64, free: Int64, cap: Int64 = 1000) -> [String]? { toDelete(kept, wanted: ["playing"], need: need, free: free, keepFree: 10, cap: cap) }
        XCTAssertEqual(ask(20, free: 100), [])
        XCTAssertEqual(ask(20, free: 5), ["old"])
        XCTAssertEqual(ask(20, free: 100, cap: 80), ["old", "recent"])
        XCTAssertNil(ask(200, free: 5))
    }

    func testAPinIsDigits() {
        XCTAssertEqual(["1234", "12345678", "123", "123456789", "12a4", "١٢٣٤"].map(isPin), [true, true, false, false, false, false])
    }

    func testARequestIsReadWhenAllOfItIsThere() throws {
        let text = "GET /signage/_/state/lobby?x=1 HTTP/1.1\r\nHost: 10.0.0.5:8090\r\nRange: bytes=0-1\r\nConnection: keep-alive\r\n\r\n"
        let (head, length) = try XCTUnwrap(RequestHead.read(Data((text + "more").utf8)))
        XCTAssertEqual(length, text.utf8.count)
        XCTAssertEqual(head.path, "/signage/_/state/lobby")
        XCTAssertEqual(head["range"], "bytes=0-1")
        XCTAssertEqual(head.once["connection"], "close")
        XCTAssertEqual(head.once.headers.filter { $0.name.lowercased() == "connection" }.count, 1)
        // The bytes may be the rest of a longer buffer.
        XCTAssertEqual(RequestHead.read(Data(("xx" + text).utf8).dropFirst(2))?.length, length)
        XCTAssertNil(RequestHead.read(Data(text.dropLast(2).utf8)))
        XCTAssertNil(RequestHead.read(Data("nonsense\r\n\r\n".utf8)))
        XCTAssertNil(RequestHead.read(Data("GET http://elsewhere/ HTTP/1.1\r\n\r\n".utf8)))
    }
}

final class ReelTests: XCTestCase {
    private func reel(_ json: String) throws -> Reel { try XCTUnwrap(Reel(Data(json.utf8))) }

    func testItemsPlayInOrderWithinTheirDatesAndWebPagesAreSkipped() throws {
        let noon: Int64 = 1_798_200_000_000 // 2026-12-25 12:00 UTC
        let show = try reel("""
        {"today":"2026-12-24","utc_offset_min":0,"items":[{"id":1,"type":"image"},{"id":2,"type":"page","url":"https://x"},
        {"id":3,"type":"video","end_date":"2026-12-24"},{"id":4,"type":"image","start_date":"2026-12-25"},
        {"id":5,"type":"countdown","target_ms":\(noon - 1),"zero_text":""},{"id":6,"type":"countdown","target_ms":\(noon - 1),"zero_text":"Go"}]}
        """)
        XCTAssertEqual(show.playable(at: noon), [0, 3, 5])
        XCTAssertEqual(show.playable(at: noon - 86_400_000), [0, 2, 4, 5])
        XCTAssertEqual([-1, 0, 1, 3, 5].map { show.next(after: $0, at: noon) }, [0, 3, 3, 5, 0])
        XCTAssertFalse(show.onlyWeb)
        XCTAssertNil(Reel().next(after: -1, at: noon))
    }

    func testTheDayIsRelaysOwn() throws {
        let late: Int64 = 1_798_241_400_000 // 2026-12-25 23:30 UTC
        XCTAssertEqual(try reel(#"{"today":"2026-12-25","utc_offset_min":60}"#).day(at: late), "2026-12-26")
        XCTAssertEqual(try reel(#"{"today":"2026-12-25","utc_offset_min":-60}"#).day(at: late), "2026-12-25")
        XCTAssertEqual(try reel(#"{"today":"2026-12-25"}"#).day(at: late + 86_400_000), "2026-12-25")
    }

    func testAScreenOfOnlyWebContentSaysSo() throws {
        XCTAssertTrue(try reel(#"{"items":[{"id":1,"type":"page"}]}"#).onlyWeb)
        XCTAssertTrue(try reel(#"{"items":[],"board":{"port":8080,"path":"/board/x"}}"#).onlyWeb)
        XCTAssertFalse(try reel(#"{"items":[]}"#).onlyWeb)
        XCTAssertTrue(try reel(#"{"gone":true}"#).isGone)
        XCTAssertNil(Reel(Data("no".utf8)))
    }

    func testTakeoversAndAlertsAreRead() throws {
        let show = try reel("""
        {"screen":{"sound":true,"rotation":90},"banner":{"text":"Nursery","count":3},
        "takeover":{"id":7,"kind":"push","mode":"timed","until":"2026-12-25T12:00:00.500+00:00","item":{"id":2,"type":"image","url":"/a.png","fit":"fill"}}}
        """)
        XCTAssertEqual(show.banner, "Nursery  (+2 more)")
        XCTAssertEqual(show.turn, 90)
        XCTAssertTrue(show.sound)
        XCTAssertEqual(show.takeover?.until, 1_798_200_000_500)
        XCTAssertEqual(show.takeover?.item?.fills, true)
        XCTAssertNil(try reel(#"{"takeover":{"id":8,"kind":"live","port":1,"path":"/x"}}"#).takeover?.item)
        XCTAssertNil(try reel(#"{"takeover":null,"banner":null}"#).takeover)
        XCTAssertEqual(readTime("2026-12-25T12:00:00Z"), 1_798_200_000_000)
        XCTAssertEqual(readTime("2026-12-25T12:00:00"), 1_798_200_000_000)
        XCTAssertNil(readTime("soon"))
    }

    func testACountdownIsWrittenAsRelaysPlayerWritesIt() {
        XCTAssertEqual([-5, 0, 1, 59_001, 3_600_000, 90_061_000, 172_800_000].map { clockText($0) },
                       ["00:00", "00:00", "00:01", "01:00", "1:00:00", "1 day 1:01:01", "2 days 0:00:00"])
    }
}
