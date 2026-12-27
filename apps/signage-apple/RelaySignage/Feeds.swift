import Foundation

// What a live display shows, as plain data: the feeds there are, how each one's messages are read, and what it says at a
// moment. No screen or network in here, so it is tested on its own. The Android app makes the same decisions in `Feeds.kt`.

/// A value out of a JSON message. Anything missing or of another kind reads as nil, empty or `Json(nil)`.
struct Json: Equatable {
    let raw: Any?

    init(_ raw: Any?) { self.raw = raw is NSNull ? nil : raw }

    init(data: Data) { self.init(try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)) }

    init(text: String) { self.init(data: Data(text.utf8)) }

    subscript(key: String) -> Json { Json((raw as? [String: Any])?[key]) }

    var exists: Bool { raw != nil }
    var string: String? { raw as? String }
    var text: String { string ?? "" }
    /// A text, or a number as text: ids are written both ways.
    var id: String { string ?? (raw as? NSNumber).map(\.stringValue) ?? "" }
    var number: Double? { (raw as? NSNumber)?.doubleValue }
    var bool: Bool? { (raw as? NSNumber)?.boolValue }
    var isTrue: Bool { bool == true }
    var list: [Json] { (raw as? [Any] ?? []).map(Json.init) }
    var fields: [String: Any] { raw as? [String: Any] ?? [:] }
    var data: Data? { raw.flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys, .fragmentsAllowed]) } }

    func with(_ key: String, _ value: Any?) -> Json {
        var out = fields
        out[key] = value
        return Json(out)
    }

    static func == (a: Json, b: Json) -> Bool { a.data == b.data }
}

// MARK: - feeds

/// One thing to show, as Relay's Panels page writes it. `raw` is kept as it came, with fields this app does not read, because
/// Relay compares what a display reports with what it was sent.
struct Feed: Equatable, Identifiable {
    let raw: Json
    /// The same feed wherever it sits in a panel's layout. A sound desk is one feed here, not one for each page.
    let id: String

    init?(_ raw: Json) {
        guard let stream = raw["stream"].string, !stream.isEmpty else { return nil }
        self.raw = raw
        id = [stream, raw["lang"].id, raw["service_type"].id, raw["desk"].id, raw["lane"].id, raw["page"].string ?? "", raw["camera"].id,
              raw["screen"].id, raw["video"].id].joined(separator: "|")
    }

    init(_ stream: String, _ more: [String: Any] = [:]) {
        self.init(Json(more.merging(["stream": stream]) { a, _ in a }))!
    }

    var stream: String { raw["stream"].text }

    static func == (a: Feed, b: Feed) -> Bool { a.raw == b.raw }

    static let transcription = Feed("transcription")

    var isCaptions: Bool { stream == "transcription" || stream == "translation" }

    /// What to follow on Relay's `/stream`, or nil for a feed that is not read from there.
    var query: String? {
        switch stream {
        case "transcription": "stream=transcription"
        case "translation": "stream=translation&lang=\(Self.safe(raw["lang"].id))"
        case "service": "stream=service&type=\(Self.safe(raw["service_type"].id))"
        case "alert", "stage", "clock": "stream=\(stream)"
        case "lyrics": "stream=lyrics&for=panel"
        case "timers": "stream=pptimers&for=panel"
        case "status": "stream=status&desk=1"
        case "sound": "stream=status&sound=1"
        case "mics": "stream=desk&view=mics&whole=1"
        case "wall": "stream=desk&view=wall&desk=\(Self.safe(raw["desk"].id))&page=1&whole=1"
        case "buttons": raw["page"].exists ? "stream=buttons&page=\(Self.safe(raw["page"].id))" : "stream=buttons"
        case "tally": "stream=tally&camera=\(Self.safe(raw["camera"].id))"
        case "signage": "stream=signage&screen=\(Self.safe(raw["screen"].id))"
        default: nil
        }
    }

    private static func safe(_ text: String) -> String {
        text.addingPercentEncoding(withAllowedCharacters: CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_")) ?? ""
    }
}

func readFeeds(_ list: Json) -> [Feed] {
    var seen = Set<String>()
    return list.list.compactMap(Feed.init).filter { seen.insert($0.id).inserted }
}

/// The most feeds Relay keeps for one display; the check-in reports the first of them.
let reportedFeeds = 4

/// What Relay lets this display do, from its last check-in.
struct Allowed: Equatable {
    var showsService = false
    var controlKey: String?
    var buttonKey: String?
    var talkKey: String?

    init() {}

    init(_ service: Json) {
        let mode = service["mode"].text
        showsService = ["show", "control", "both"].contains(mode)
        controlKey = ["control", "both"].contains(mode) ? service["key"].string : nil
        buttonKey = service["button_key"].string
        talkKey = service["talk_key"].string
    }
}

struct Choices: Equatable, Identifiable {
    var title: String
    var feeds: [Feed]
    var id: String { title }
}

/// Everything this Relay has to show, in groups. `offers` is its `/api/targets`.
func choices(_ offers: Json, _ allowed: Allowed, canTalk: Bool) -> [Choices] {
    var out: [Choices] = []
    func add(_ title: String, _ feeds: [Feed]) { if !feeds.isEmpty { out.append(Choices(title: title, feeds: feeds)) } }

    add("Captions", [.transcription] + offers["live"].list.map { Feed("translation", ["lang": $0["target"].text]) })
    var service: [Feed] = allowed.showsService ? offers["service"].list.map { Feed("service", ["service_type": $0["service_type"].id]) } : []
    let pro = offers["propresenter"]
    if pro["lyrics"].isTrue { service.append(Feed("lyrics")) }
    if pro["timers"].isTrue { service.append(Feed("timers")) }
    if offers["stage"].isTrue { service.append(Feed("stage")) }
    if offers["clock"].isTrue { service.append(Feed("clock")) }
    add("Service", service)
    add("Screens and video", offers["signage"].list.compactMap { $0["screen"].number.map { Feed("signage", ["screen": Int($0)]) } }
        + offers["video"].list.compactMap { $0["video"].number.map { Feed("video", ["video": Int($0)]) } })
    let desks = offers["desks"].list
    add("Sound", (offers["status"].isTrue ? [Feed("sound")] : [])
        + (desks.isEmpty ? [] : [Feed("mics")])
        + desks.compactMap { desk in deskRef(desk).map { Feed("wall", ["desk": $0, "page": 1]) } })
    var team: [Feed] = [Feed("alert")]
    if offers["status"].isTrue { team.append(Feed("status")) }
    if offers["buttons"].isTrue { team.append(Feed("buttons")) }
    team += offers["button_pages"].list.map { Feed("buttons", ["page": $0["page"].text]) }
    team += offers["tally"].list.compactMap { $0["n"].number.map { Feed("tally", ["camera": Int($0)]) } }
    if offers["paging"].exists { team.append(Feed("paging")) }
    if canTalk { team += offers["talk"].list.compactMap { lane in laneOf(lane).map { Feed("talk", ["lane": $0]) } } }
    add("Team", team)
    return out
}

private func deskRef(_ desk: Json) -> String? { desk["ref"].string ?? desk["desk"].string ?? desk["id"].string }
private func laneOf(_ lane: Json) -> String? { lane["lane"].string ?? lane["id"].string }

/// "CHINESE_SIMPLIFIED" as someone would write it.
func languageWords(_ code: String) -> String { code.split(separator: "_").map { $0.capitalized }.joined(separator: " ") }

func title(_ feed: Feed, _ offers: Json) -> String {
    func named(_ list: String, _ has: (Json) -> Bool) -> String? {
        offers[list].list.first(where: has).map { $0["name"].string ?? $0["label"].text }.flatMap { $0.isEmpty ? nil : $0 }
    }
    let raw = feed.raw
    switch feed.stream {
    case "transcription": return offers["source"]["label"].string ?? "Transcription"
    case "translation": return named("live") { $0["target"].text == raw["lang"].text } ?? languageWords(raw["lang"].text)
    case "service": return named("service") { $0["service_type"].id == raw["service_type"].id } ?? "Service"
    case "alert": return "Alerts"
    case "lyrics": return "Lyrics"
    case "timers": return "ProPresenter timers"
    case "status": return "Status"
    case "clock": return "Clock"
    case "stage": return "Stage timer"
    case "sound": return "Sound level"
    case "mics": return "Microphones"
    case "wall": return named("desks") { deskRef($0) == raw["desk"].string } ?? "Sound desk"
    case "buttons": return raw["page"].exists ? named("button_pages") { $0["page"].text == raw["page"].text } ?? "Buttons" : "Buttons"
    case "tally": return named("tally") { $0["n"].id == raw["camera"].id } ?? "Camera \(raw["camera"].id)"
    case "signage": return named("signage") { $0["screen"].id == raw["screen"].id } ?? "Signage"
    case "video": return named("video") { $0["video"].id == raw["video"].id } ?? "Video"
    case "paging": return "Parent paging"
    case "talk": return raw["lane"].text == "intercom" ? "Intercom" : named("talk") { laneOf($0) == raw["lane"].string } ?? "Talkback"
    default: return "Unknown feed"
    }
}

/// What a caption feed follows now: a language that is not live is replaced by the transcription until it is.
func resolved(_ feed: Feed, _ offers: Json) -> (feed: Feed, note: String) {
    guard feed.stream == "translation", offers["live"].exists,
          !offers["live"].list.contains(where: { $0["target"].text == feed.raw["lang"].text }) else { return (feed, "") }
    return (.transcription, "\(languageWords(feed.raw["lang"].text)) is not live")
}

func isRightToLeft(_ feed: Feed, _ offers: Json) -> Bool {
    let iso = feed.stream == "translation" ? offers["live"].list.first { $0["target"].text == feed.raw["lang"].text }?["iso"].text : offers["source"]["iso"].text
    let language = (iso ?? "").lowercased().prefix { $0 != "-" && $0 != "_" }
    return ["ar", "he", "iw", "fa", "ur", "ps", "sd", "ug", "yi", "dv", "ckb"].contains(String(language))
}

// MARK: - captions

struct Captions: Equatable {
    struct Line: Equatable, Identifiable {
        var id: Int
        var text: String
    }

    private static let keep = 500
    var lines: [Line] = []
    /// The words of the line still being said.
    var open = ""

    mutating func read(_ message: Json) {
        let seq = message["seq"].number.map { Int($0) }
        if message["type"].text == "snapshot" {
            lines = message["lines"].list.suffix(Self.keep).compactMap { line in line["seq"].number.map { Line(id: Int($0), text: line["text"].text) } }
            open = message["open"].text
        } else if !message["type"].exists, let seq {
            guard message["final"].isTrue else {
                open = message["text"].string ?? open + message["delta"].text
                return
            }
            open = ""
            let text = message["text"].text
            guard !text.isEmpty else { return }
            lines.removeAll { $0.id == seq }
            lines.append(Line(id: seq, text: text))
            lines.removeFirst(max(0, lines.count - Self.keep))
        }
    }
}

// MARK: - what a feed has said

/// Everything heard on one feed. Times are this device's own seconds since it started: its clock may be wrong, so a message
/// is counted on from the moment it was heard.
struct Heard: Equatable {
    enum Link: Equatable { case connecting, open, lost, refused }

    var link = Link.connecting
    var captions = Captions()
    var message = Json(nil)
    var at = 0.0
    /// When the link was last open.
    var seen = 0.0

    mutating func read(_ said: Json, now: Double) {
        link = .open
        seen = now
        if said["type"].text == "targets" { return }
        if said["type"].text == "service_tick" {
            // Only proof that Planning Center still answers.
            message = message.with("updated_at", said["updated_at"].raw)
            return
        }
        captions.read(said)
        message = said
        at = now
    }

    /// Seconds since the message.
    func since(_ now: Double) -> Double { max(0, now - at) }
}

// MARK: - what it looks like

enum Tone: Equatable { case plain, quiet, good, warn, bad, info }

/// Something a tap does.
enum Act: Equatable {
    case button(page: String?, id: String)
    case alert(String)
    case service(String, ask: String?)
    case page(kid: String)
    case arrived(page: String)
    case pairAgain
    case nextMeter
}

struct Cell: Equatable, Identifiable {
    var id: String
    var title: String
    var sub = ""
    var value = ""
    var tone = Tone.plain
    /// The colour someone gave it, as 0xRRGGBB.
    var fill: UInt32?
    var lit = false
    /// Shown when the row is opened.
    var more = ""
    var act: Act?
}

enum Part: Equatable {
    /// As wide as there is room for: a clock, a countdown, a tally.
    case big(String, Tone)
    /// Large and wrapped: lyrics, a message.
    case words(String, Tone)
    case text(String, Tone)
    case rows([Cell])
    case tiles([Cell])
    /// Bars from 0 to 1.
    case bars([Double])
}

struct Face: Equatable {
    var title: String
    var note = ""
    var noteTone = Tone.warn
    var parts: [Part] = []
    var captions: Captions?
    var rightToLeft = false
    /// The whole of it in one colour: a camera's tally.
    var flood: Tone?
    /// Buttons that stay in sight below the rest.
    var actions: [Cell] = []
    /// The row to keep in sight.
    var current: String?

    static func saying(_ title: String, _ words: String) -> Face { Face(title: title, parts: [.text(words, .quiet)]) }
}

/// What a face needs beside its feed's own messages.
struct Around {
    var offers = Json(nil)
    var allowed = Allowed()
    var paging = Paging()
    /// How each feed's last press went.
    var said: [String: String] = [:]
    /// Which sound meter is shown.
    var meter = 0
    var hour24 = false
}

/// 65 is "1:05", 3725 is "1:02:05" and -5 is "-0:05".
func span(_ seconds: Double) -> String {
    let s = Int(abs(seconds).rounded(.down).clamped(to: 0...359_999))
    let text = s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
    return seconds <= -1 ? "-" + text : text
}

private extension Comparable {
    func clamped(to range: ClosedRange<Self>) -> Self { min(max(self, range.lowerBound), range.upperBound) }
}

/// A countdown says 0:01 until it is over; a count up says 0:00 for its first second.
func wholeSeconds(_ seconds: Double, down: Bool) -> Double { down && seconds > 0 ? seconds.rounded(.up) : seconds.rounded(.towardZero) }

/// The time of day at `epoch` in a zone `offset` seconds ahead of UTC.
func timeOfDay(_ epoch: Double, offset: Double, hour24: Bool) -> String {
    guard epoch.isFinite, offset.isFinite, abs(epoch) < 1e12, abs(offset) < 1e6 else { return "" }
    let day = (Int((epoch + offset).rounded(.down)) % 86_400 + 86_400) % 86_400
    let (h, m, s) = (day / 3600, day / 60 % 60, day % 60)
    return hour24 ? String(format: "%02d:%02d:%02d", h, m, s) : String(format: "%d:%02d:%02d %@", (h + 11) % 12 + 1, m, s, h < 12 ? "AM" : "PM")
}

private let colours: [String: UInt32] = ["red": 0xD64545, "green": 0x3FA34D, "yellow": 0xD9B52F, "blue": 0x3D6FD6, "purple": 0x8E5BC2,
                                         "cyan": 0x2FB4C2, "white": 0xD0D0D0, "orange": 0xD9802F, "pink": 0xD65B9A]

func colour(_ word: String) -> UInt32? {
    if let named = colours[word.lowercased()] { return named }
    return word.hasPrefix("#") && word.count == 7 ? UInt32(word.dropFirst(), radix: 16) : nil
}

private let away = "Relay is offline or this device is not connected"

/// How long a feed's last message is still the truth once Relay is out of reach. Captions, lyrics and lists stay up.
private let staleAfter: [String: Double] = ["status": 20, "sound": 20, "tally": 16, "timers": 40, "mics": 20, "wall": 20, "clock": 600, "stage": 600]

/// What a feed says at `now`.
func face(_ feed: Feed, _ heard: Heard, _ around: Around, now: Double) -> Face {
    let name = title(feed, around.offers)
    if feed.stream == "paging" { return pagingFace(name, around) }
    guard feed.query != nil else { return .saying(name, "This app cannot show this feed. Update the app.") }
    if heard.link == .refused { return .saying(name, refusedWords(feed.stream)) }
    let lost = heard.link == .lost
    if !heard.message.exists { return .saying(name, lost ? away : "Connecting to Relay") }
    if lost, let limit = staleAfter[feed.stream], now - heard.seen > limit {
        return feed.stream == "tally" ? Face(title: name, parts: [.big("NO TALLY", .plain)], flood: .quiet) : .saying(name, away)
    }
    var out: Face
    let m = heard.message
    switch feed.stream {
    case "transcription", "translation":
        let shown = resolved(feed, around.offers)
        out = Face(title: name, note: shown.note, captions: heard.captions, rightToLeft: isRightToLeft(shown.feed, around.offers))
    case "service": out = serviceFace(name, heard, around, now)
    case "alert": out = alertFace(name, m)
    case "lyrics": out = lyricsFace(name, m)
    case "timers": out = timersFace(name, heard, now)
    case "status": out = statusFace(name, heard, now)
    case "clock": out = clockFace(name, heard, around, now)
    case "stage": out = stageFace(name, heard, now)
    case "sound": out = soundFace(name, m, around)
    case "mics", "wall": out = deskFace(name, m)
    case "buttons": out = buttonsFace(name, feed, m, around)
    case "tally": out = tallyFace(name, m)
    default: out = Face(title: name)
    }
    if let said = around.said[feed.id], !said.isEmpty { out.note = said }
    if lost { out.note = away }
    return out
}

private func refusedWords(_ stream: String) -> String {
    switch stream {
    case "service": "The service is not shown on this display. Allow it for this display on Relay's Panels page."
    case "lyrics": "Relay is not offering lyrics. Switch them on for panels under ProPresenter in Relay."
    case "timers": "Relay is not offering timers. Set up ProPresenter in Relay."
    case "stage": "Relay is not offering the stage timer. Switch it on in Relay."
    case "mics", "wall": "Relay is not offering the sound desks. Switch Audio Mixers on in Relay."
    case "signage": "Signage is off in Relay"
    default: "Relay is not offering this. It may be switched off, or Relay may need an update."
    }
}

private func clockFace(_ name: String, _ heard: Heard, _ around: Around, _ now: Double) -> Face {
    let m = heard.message, since = heard.since(now)
    let at = (m["server_time"].number ?? 0) + since
    var parts: [Part] = [.big(timeOfDay(at, offset: m["utc_offset_s"].number ?? 0, hour24: around.hour24), .plain)]
    if let left = m["speaker"]["left_s"].number.map({ wholeSeconds($0 - since, down: true) }) {
        let tone: Tone = left <= (m["red_s"].number ?? 30) ? .bad : left <= (m["amber_s"].number ?? 120) ? .warn : .good
        parts += [.text(m["speaker"]["title"].text, .quiet), .big(span(left), tone)]
    }
    if let starts = m["next"]["starts_at"].number {
        let left = wholeSeconds(starts - at, down: true)
        parts.append(.rows([Cell(id: "next", title: m["next"]["name"].text, sub: "Next service", value: left > 0 ? "in \(span(left))" : "now")]))
    }
    return Face(title: name, parts: parts)
}

private func stageFace(_ name: String, _ heard: Heard, _ now: Double) -> Face {
    let m = heard.message, up = m["kind"].text == "up"
    let server = (m["server_time"].number ?? 0) + heard.since(now)
    let label = m["label"].text
    var seconds = m["held"].number ?? 0
    if m["running"].isTrue, let at = m["at"].number { seconds = wholeSeconds(up ? server - at : at - server, down: !up) }
    let idle = label.isEmpty && (m["total"].number ?? 0) == 0 && !m["running"].isTrue && seconds == 0
    let tone: Tone = idle ? .quiet : up ? .plain : seconds <= (m["alert"].number ?? 0) ? .bad : seconds <= (m["warn"].number ?? 0) ? .warn : .good
    var parts: [Part] = []
    if !label.isEmpty { parts.append(.text(label, .quiet)) }
    parts.append(.big(span(seconds), tone))
    if !idle, !m["running"].isTrue { parts.append(.text("Paused", .quiet)) }
    if m["message"].exists, m["message"]["until"].number.map({ $0 > server }) ?? true { parts.append(.words(m["message"]["text"].text, .warn)) }
    return Face(title: name, parts: parts)
}

private func timersFace(_ name: String, _ heard: Heard, _ now: Double) -> Face {
    let m = heard.message
    guard m["enabled"].isTrue else { return .saying(name, "ProPresenter is not set up in Relay") }
    guard m["live"].isTrue else { return .saying(name, "ProPresenter is not answering") }
    let rows = m["timers"].list
    guard !rows.isEmpty else { return .saying(name, "No timers to show") }
    var parts: [Part] = []
    for row in rows {
        let state = row["state"].text, down = row["dir"].text != "up"
        let running = state == "running" || state == "overrunning"
        let moved = running ? heard.since(now) : 0
        let seconds = wholeSeconds((row["value"].number ?? 0) + (down ? -moved : moved), down: down)
        let words = ["complete": "Finished", "overrunning": "Overrunning", "overran": "Overran", "running": ""][state] ?? "Stopped"
        // Relay says the colour as of its message; a countdown can cross a limit before the next one.
        var tone: Tone = ["amber": .warn, "red": .bad, "over": .bad][row["level"].text] ?? (running ? .good : .quiet)
        if running, down { tone = seconds <= (m["red_s"].number ?? 0) ? .bad : seconds <= (m["amber_s"].number ?? 0) ? .warn : .good }
        parts += [.text(words.isEmpty ? row["name"].text : "\(row["name"].text) · \(words)", .quiet), .big(span(seconds), tone)]
    }
    return Face(title: name, parts: parts)
}

private func lyricsFace(_ name: String, _ m: Json) -> Face {
    guard m["enabled"].isTrue else { return .saying(name, "Lyrics are switched off for panels") }
    guard m["live"].isTrue else { return .saying(name, "No song on screen") }
    var out = Face(title: m["title"].text.isEmpty ? name : m["title"].text, note: m["part"].text, noteTone: .quiet, parts: [.words(m["text"].text, .plain)])
    if !m["next"].text.isEmpty { out.parts.append(.text("Next: " + m["next"].text.split(whereSeparator: \.isNewline).joined(separator: " "), .quiet)) }
    return out
}

private func alertFace(_ name: String, _ m: Json) -> Face {
    let buttons = m["buttons"].list
    guard !buttons.isEmpty else { return .saying(name, "No alert buttons are set up in Relay") }
    return Face(title: name, parts: [.tiles(buttons.map { b in
        let state = b["state"].text, reply = b["reply"].text, from = b["from"].text
        let sub = switch state {
        case "on": "Calling\(from.isEmpty ? "" : " from \(from)"). Tap to stop."
        case "seen": "Seen\(b["seen_on"].text.isEmpty ? "" : " on \(b["seen_on"].text)")\(reply.isEmpty ? "" : ": \(reply)")"
        case "missed": "Nobody answered"
        case "cancelled": "Stopped"
        default: ""
        }
        let tone: Tone = ["on": .bad, "seen": .good, "missed": .warn][state] ?? .plain
        return Cell(id: b["id"].id, title: b["name"].text, sub: sub, tone: tone, lit: state == "on", act: .alert(b["id"].id))
    })])
}

private func buttonsFace(_ name: String, _ feed: Feed, _ m: Json, _ around: Around) -> Face {
    let buttons = m["buttons"].list, page = feed.raw["page"].string
    guard !buttons.isEmpty else { return .saying(name, page == nil ? "No buttons are set up in Relay" : "This page has no buttons now") }
    let may = around.allowed.buttonKey != nil
    var out = Face(title: m["title"].text.isEmpty ? name : m["title"].text, parts: [.tiles(buttons.map { b in
        Cell(id: b["id"].id, title: b["label"].text, fill: colour(b["colour"].text), lit: b["on"].isTrue, act: may ? .button(page: page, id: b["id"].id) : nil)
    })])
    if !may {
        out.note = "This display may not press buttons. Allow it on Relay's Panels page."
    } else if let more = m["more"].number, more > 0 {
        out.note = "\(Int(more)) more are not shown"
        out.noteTone = .quiet
    }
    return out
}

private func tallyFace(_ name: String, _ m: Json) -> Face {
    func says(_ word: String, _ flood: Tone) -> Face { Face(title: m["name"].text.isEmpty ? name : m["name"].text, parts: [.big(word, .plain)], flood: flood) }
    if m["active"].bool == false { return says("NO SWITCHER", .quiet) }
    if m["known"].bool == false { return says("NO SUCH CAMERA", .quiet) }
    if m["program"].isTrue { return says("ON AIR", .bad) }
    if m["preview"].isTrue { return says("PREVIEW", .good) }
    return says("STANDBY", .plain)
}

private func deskFace(_ name: String, _ m: Json) -> Face {
    if m["gone"].isTrue { return .saying(name, "That sound desk is no longer set up") }
    let wall = m["view"].text == "wall"
    // A mute the desk has not said is unknown, never drawn as open or muted.
    func mute(_ c: Json) -> (String, Tone) { c["muted"].bool.map { $0 ? ("Muted", .bad) : ("Open", .good) } ?? ("Not known", .quiet) }
    let cells = m[wall ? "strips" : "tiles"].list.enumerated().map { at, c in
        let (words, tone) = mute(c), db = c["db"].number
        return Cell(id: "\(at)", title: wall ? c["name"].text : c["who"].text, sub: wall ? words : [c["role"].text, words].filter { !$0.isEmpty }.joined(separator: " · "),
                    value: wall ? [c["n"].id, db.map { $0 <= -90 ? "-∞ dB" : String(format: "%.1f dB", $0) } ?? ""].filter { !$0.isEmpty }.joined(separator: " · ") : c["n"].id,
                    tone: tone, fill: wall ? colour(c["colour"].text) : nil)
    }
    var out = Face(title: m["name"].text.isEmpty ? name : m["name"].text, note: m["scene"].text, noteTone: .quiet, parts: cells.isEmpty ? [.text("Nothing to show", .quiet)] : [.tiles(cells)])
    if !m["connected"].isTrue {
        out.note = "The sound desk does not answer"
        out.noteTone = .warn
    }
    return out
}

private func soundFace(_ name: String, _ m: Json, _ around: Around) -> Face {
    let sound = m["sound"]
    guard sound.exists else { return .saying(name, "No sound meter is on. Turn one on in Relay.") }
    let sources = sound["sources"].fields.sorted { $0.key < $1.key }.map { Json($0.value) }
    // Relay's own choice first, then every meter by itself.
    let all = sources.count > 1 ? sources : [sources.first ?? sound]
    let r = all[((around.meter % all.count) + all.count) % all.count]
    let mix = r["kind"].text == "mix", calibrated = r["calibrated"].isTrue, spl = calibrated && !mix
    let level = r["a_slow"].number
    func db(_ value: Double?) -> String { value.map { "\(Int($0.rounded()))" } ?? "--" }
    let warn = r["warn_db"].number ?? .infinity, limit = r["limit_db"].number ?? .infinity
    let tone: Tone = !spl || level == nil ? .plain : level! >= limit ? .bad : level! >= warn ? .warn : .good
    var out = Face(title: r["label"].text.isEmpty ? name : r["label"].text, parts: [
        .big("\(db(level)) dB", tone), .text(spl ? "A slow, dB SPL" : "A slow", .quiet),
        .rows([Cell(id: "leq", title: "Average (Leq A)", value: db(r["leq_a"].number)), Cell(id: "c", title: "C slow", value: db(r["c_slow"].number))]
            + (spl ? [Cell(id: "limits", title: "Warning and limit", value: "\(db(r["warn_db"].number)) and \(db(r["limit_db"].number))")] : [])),
    ])
    let bands = r["bands"].list.compactMap(\.number)
    if !bands.isEmpty { out.parts.insert(.bars(bands.map { (($0 - 20) / 100).clamped(to: 0...1) }), at: 2) }
    if r["state"].text != "ok" {
        out.note = "No signal on the meter input"
    } else if mix {
        out.note = "Mix level, not room SPL"
    } else if !calibrated {
        out.note = "Not calibrated: levels are relative"
    }
    if all.count > 1 { out.actions = [Cell(id: "next", title: "Next meter", act: .nextMeter)] }
    return out
}

private func statusFace(_ name: String, _ heard: Heard, _ now: Double) -> Face {
    let m = heard.message
    let server = (m["server_time"].number ?? 0) + heard.since(now)
    func elapsed(_ from: Json) -> String { from.number.map { span(max(0, server - $0)) } ?? "" }
    let streams = m["streams"].list
    let air: (String, Tone) = streams.isEmpty ? ("NOT WATCHED", .quiet) : m["on_air"].bool.map { $0 ? ("ON AIR", .bad) : ("OFF AIR", .quiet) } ?? ("UNKNOWN", .quiet)
    var rows: [Cell] = streams.enumerated().map { at, s in
        let on = s["on_air"].bool
        let when = on == true ? "live \(elapsed(s["live_since"]))".trimmingCharacters(in: .whitespaces) : on == false ? "off air" : "not known"
        let health = ["ok": ("healthy", Tone.good), "warn": ("needs a look", .warn), "error": ("trouble", .bad)][s["health"].text] ?? ("standing by", .quiet)
        let watching = s["viewers"].number.map { "\(Int($0)) watching" } ?? ""
        return Cell(id: "s\(at)", title: s["label"].text, sub: [health.0, watching].filter { !$0.isEmpty }.joined(separator: " · "), value: when, tone: health.1)
    }
    if m["recording"].exists { rows.append(Cell(id: "rec", title: "Recording", value: elapsed(m["recording"]["since"]), tone: .bad)) }
    let running = m["running"].isTrue
    rows.append(Cell(id: "captions", title: "Captions", value: running ? "on \(elapsed(m["started_at"]))".trimmingCharacters(in: .whitespaces) : "off", tone: running ? .good : .quiet))
    let input: (String, Tone) = ["ok": ("OK", Tone.good), "silent": ("Silent", .warn), "clipping": ("Clipping", .bad), "lost": ("Lost", .bad)][m["input"]["state"].text] ?? ("Off", .quiet)
    let dbfs = m["input"]["dbfs"].number.map { "\(Int($0.rounded())) dBFS" } ?? ""
    rows.append(Cell(id: "input", title: "Audio input", sub: dbfs, value: input.0, tone: input.1))
    let languages = m["languages"].list.map(\.text)
    if !languages.isEmpty { rows.append(Cell(id: "languages", title: "Languages", sub: languages.joined(separator: ", "), value: "\(languages.count)")) }
    rows.append(Cell(id: "viewers", title: "Caption viewers", value: m["viewers"].number.map { "\(Int($0))" } ?? "--"))
    let desk = m["desk"]
    if !desk["scene"].text.isEmpty { rows.append(Cell(id: "scene", title: "Desk scene", value: desk["scene"].text)) }
    for (at, mic) in desk["mics"].list.enumerated() {
        let muted = mic["muted"].bool
        rows.append(Cell(id: "m\(at)", title: mic["name"].text, value: muted.map { $0 ? "Muted" : "Open" } ?? "Not known", tone: muted.map { $0 ? .bad : .good } ?? .quiet))
    }
    return Face(title: name, parts: [.big(air.0, air.1), .rows(rows)])
}

private func serviceFace(_ name: String, _ heard: Heard, _ around: Around, _ now: Double) -> Face {
    let m = heard.message
    guard m["followed"].isTrue else { return .saying(name, "Relay does not follow this service") }
    let service = m["name"].text.isEmpty ? name : m["name"].text
    let since = heard.since(now)
    let left = m["item_left_s"].number, over = m["service_over_s"].number
    let current = m["current_item"].id, next = m["next_item"].id
    guard m["plan"].exists else { return .saying(service, m["reachable"].isTrue ? "No service planned today" : "Planning Center unreachable") }
    var parts: [Part] = []
    if !current.isEmpty, let left {
        let shown = wholeSeconds(left - since, down: true)
        parts.append(.big(span(shown), shown < 0 ? .bad : shown <= 30 ? .warn : .good))
    }
    let rows = m["items"].list.map { item -> Cell in
        let id = item["id"].id, kind = item["type"].text, length = item["length"].number ?? 0
        let order = item["sequence"].list.map(\.text).filter { !$0.isEmpty }.joined(separator: ", ")
        let song = kind == "song" ? [item["key"].text.isEmpty ? "" : "Key \(item["key"].text)", order.isEmpty ? item["arrangement"].text : order] : []
        let notes = item["notes"].list.map { [$0["category"].text, $0["content"].text].filter { !$0.isEmpty }.joined(separator: ": ") }.filter { !$0.isEmpty }
        return Cell(id: id, title: item["title"].text, sub: ((id == next ? ["Next"] : []) + song).filter { !$0.isEmpty }.joined(separator: " · "),
                    value: kind == "header" || length <= 0 ? "" : span(length), tone: kind == "header" ? .quiet : .plain, lit: !id.isEmpty && id == current, more: notes.joined(separator: "\n"))
    }
    parts.append(rows.isEmpty ? .text("The plan is empty", .quiet) : .rows(rows))

    var state = "Not live"
    var tone = Tone.quiet
    if !m["reachable"].isTrue {
        (state, tone) = ("Planning Center unreachable", .warn)
    } else if !current.isEmpty {
        state = "Live"
        if let over {
            // The item's own time is already counted; only what it runs over is new.
            let at = over + max(0, since - max(0, left ?? 0))
            state = abs(at) < 30 ? "Service on time" : "Service \(span(abs(at))) \(at > 0 ? "behind" : "ahead")"
            tone = at >= 30 ? .warn : .good
        }
        if !m["controller"].text.isEmpty { state += " · \(m["controller"].text) is controlling" }
    }
    var out = Face(title: service, note: state, noteTone: tone, parts: parts, current: current.isEmpty ? nil : current)
    if around.allowed.controlKey != nil {
        let other = m["controller"].text
        if m["relay_controls"].isTrue {
            out.actions = [Cell(id: "previous", title: "Previous", act: .service("previous", ask: nil)), Cell(id: "next", title: "Next", lit: true, act: .service("next", ask: nil)),
                           Cell(id: "release", title: "Release", act: .service("release", ask: nil))]
        } else {
            out.actions = [Cell(id: "take", title: "Take control", act: .service("take_control", ask: other.isEmpty ? nil : "Take control from \(other)?"))]
        }
    }
    return out
}

// MARK: - parent paging

/// Parent paging as this display knows it. Children's names come over a connection to one certificate only: the one the
/// operator compared with the code shown here.
struct Paging: Equatable {
    enum Phase: Equatable { case connecting, pair, noRoom, ok, changed, unreachable, notOffered }

    var phase = Phase.connecting
    var code = ""
    var state = Json(nil)

    /// The pages open now.
    var pages: Set<String> { Set(state["pages"].list.map { $0["id"].id }) }
}

private func pagingFace(_ name: String, _ around: Around) -> Face {
    let paging = around.paging
    let said = around.said["paging"] ?? ""
    func says(_ words: String) -> Face {
        var out = Face.saying(name, words)
        out.note = said
        return out
    }
    switch paging.phase {
    case .connecting: return says("Connecting to Relay")
    case .noRoom: return says("This display's room is gone. Choose another in Relay.")
    case .unreachable: return says("Relay did not answer")
    case .notOffered: return says("Parent paging is off in Relay")
    case .changed:
        var out = says("Relay's certificate is not the one this display was paired with. Choose Pair again, then pair it in Relay.")
        out.actions = [Cell(id: "pair", title: "Pair again", act: .pairAgain)]
        return out
    case .pair:
        return Face(title: name, note: said, parts: [
            .text("To use parent paging here, open Parent paging in Relay, check that it shows this code, and pair this display with a room.", .quiet), .big(paging.code, .good),
        ])
    case .ok: break
    }
    let s = paging.state
    let words = ["shown": ("On screen", Tone.good), "sent": ("Sent to ProPresenter", .good), "pending": ("Not on screen yet", .warn)]
    let names = Dictionary(s["kids"].list.map { ($0["page"].id, $0["name"].text) }) { a, _ in a }
    let pages = s["pages"].list.map { p -> Cell in
        let (status, tone) = words[p["status"].text] ?? ("Waiting for the booth", .warn)
        return Cell(id: "p" + p["id"].id, title: names[p["id"].id] ?? p["code"].text, sub: status, value: "Parent arrived", tone: tone, lit: true, act: .arrived(page: p["id"].id))
    }
    let kids = s["kids"].list.map { k in
        k["page"].id.isEmpty ? Cell(id: "k" + k["id"].id, title: k["name"].text, sub: k["code"].text, value: "Page", act: .page(kid: k["id"].id))
            : Cell(id: "k" + k["id"].id, title: k["name"].text, sub: k["code"].text, value: "Paged", tone: .good)
    }
    var out = Face(title: s["room"].text.isEmpty ? name : s["room"].text, note: said.isEmpty ? s["note"].text : said)
    if !pages.isEmpty { out.parts.append(.rows(pages)) }
    out.parts.append(kids.isEmpty ? .text("Nobody is checked in to this room", .quiet) : .rows(kids))
    if let more = s["more"].number, more > 0 { out.parts.append(.text("\(Int(more)) more are not listed", .quiet)) }
    return out
}

/// What a certificate and the key make to compare: the first 64 bits of the SHA-256 of what this returns.
func pairingWords(certificate: String, key: String) -> String { certificate.lowercased().filter { $0 != ":" } + ":" + key }

func pairingCode(_ sha256Hex: String) -> String {
    let digits = Array(sha256Hex.uppercased().prefix(16))
    return stride(from: 0, to: digits.count, by: 4).map { String(digits[$0..<min($0 + 4, digits.count)]) }.joined(separator: " ")
}

// MARK: - presses

func pressWords(status: Int, error: String) -> String {
    if (200...299).contains(status) { return "" }
    switch error {
    case "not_allowed", "bad_key", "unknown_panel": return "This display may not do that"
    case "too_fast": return "Too fast: try again"
    case "not_controlling": return "Take control first"
    case "no_plan", "not_followed", "not_connected": return "No service to control"
    case "unreachable": return "Planning Center unreachable"
    case "unknown_button": return "That button is gone"
    default: return status == 0 ? "Relay did not answer" : status == 404 ? "Relay does not know that any more" : status == 502 ? "Nothing answered" : "Relay refused"
    }
}

// MARK: - alerts and messages sent to this display

struct Notice: Equatable, Identifiable {
    enum Level: String { case info, attention, urgent }

    var id: String
    var isAlert: Bool
    var text: String
    var from: String
    var level: Level
    /// A line over what is shown, not all of the screen.
    var banner: Bool
    /// When it ends by itself, on this device's own seconds.
    var until: Double
}

func readNotice(_ old: [Notice], _ m: Json, now: Double) -> [Notice] {
    let id = m["id"].id, kind = m["type"].text
    switch kind {
    case "alert", "message":
        let isAlert = kind == "alert"
        let level = Notice.Level(rawValue: m["level"].text) ?? (isAlert ? .urgent : .info)
        // A lost `alert_end` does not leave it up for ever.
        let notice = Notice(id: id, isAlert: isAlert, text: m[isAlert ? "to" : "text"].text, from: m["from"].text, level: level, banner: !isAlert && m["banner"].isTrue,
                            until: now + max(1, m["ends_in_s"].number ?? 60) + 5)
        return Array((old.filter { $0.id != id || $0.isAlert != isAlert } + [notice]).suffix(32))
    case "alert_end": return old.filter { !$0.isAlert || $0.id != id }
    case "message_end": return old.filter { $0.isAlert || $0.id != id }
    default: return old
    }
}

/// Whether a flashing notice is on its second colours at `now`. Once a second, never faster: more than three flashes a
/// second can bring on a seizure.
func isFlashed(_ level: Notice.Level, now: Double) -> Bool { level != .info && Int(now * 2) % 2 == 1 }

// MARK: - the lock

/// Whether what this display shows can be changed on it, as set on Relay's Panels page.
struct Lock: Equatable {
    var locked = false
    var pin = ""
    var openFor = 300.0

    init() {}

    init(_ policy: Json) {
        locked = policy["lock"].isTrue
        pin = policy["pin"].string.flatMap { isPin($0) ? $0 : nil } ?? ""
        openFor = max(30, policy["unlock_s"].number ?? 300)
    }
}

// MARK: - talking

let talkRate = 24_000

/// Sound as the microphone gave it, made what Relay hears: mono at 24 kHz.
func toLane(_ pcm: [Int16], rate: Int, channels: Int) -> [Int16] {
    guard rate > 0, channels > 0, rate != talkRate || channels != 1 else { return pcm }
    let frames = pcm.count / channels
    guard frames > 0 else { return [] }
    func mono(_ frame: Int) -> Double {
        let at = min(frame, frames - 1) * channels
        return (0..<channels).reduce(0.0) { $0 + Double(pcm[at + $1]) } / Double(channels)
    }
    return (0..<frames * talkRate / rate).map { i in
        let at = Double(i) * Double(rate) / Double(talkRate), before = Int(at)
        return Int16((mono(before) + (mono(before + 1) - mono(before)) * (at - Double(before))).rounded())
    }
}

/// What is said while the button is held, cut into requests that go out one at a time and in order.
struct TalkQueue {
    struct Piece: Equatable {
        var seq: Int
        var pcm: [Int16]
        var end: Bool
    }

    /// Sent as soon as a tenth of a second is said, and never more than Relay takes at once.
    private static let least = talkRate / 10, most = talkRate / 5
    /// With this much waiting, the network is too slow to be heard in time.
    private static let tooMuch = talkRate * 6

    private var waiting: [Int16] = []
    private var seq = 0
    private(set) var released = false

    var isTooSlow: Bool { waiting.count > Self.tooMuch }
    /// Let go before anything was heard: there is nothing to tell Relay.
    var isEmpty: Bool { released && seq == 0 && waiting.isEmpty }

    mutating func hear(_ pcm: [Int16]) { if !released { waiting += pcm } }

    mutating func letGo() { released = true }

    /// The next request, or nil while there is too little to send.
    mutating func next() -> Piece? {
        guard released || waiting.count >= Self.least else { return nil }
        let part = Array(waiting.prefix(Self.most))
        waiting.removeFirst(part.count)
        defer { seq += 1 }
        return Piece(seq: seq, pcm: part, end: released && waiting.isEmpty)
    }
}

func talkWords(status: Int, error: String) -> String? {
    if status == 200 { return nil }
    if status == 403 { return "This display may not talk" }
    if status == 404 { return "Talkback is off" }
    if status == 409 { return error == "too_long" ? "Stopped at 30 seconds" : error == "busy" ? "Talkback is busy" : "Relay cannot transcribe" }
    return "Not sent: \(away)"
}
