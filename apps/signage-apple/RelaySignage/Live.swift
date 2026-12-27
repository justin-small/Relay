import AVFoundation
import SwiftUI
import UIKit

/// One of Relay's streams and what has been heard on it. Feeds that read the same stream share it.
@MainActor
final class Channel: ObservableObject {
    @Published fileprivate(set) var heard = Heard()
    fileprivate var task: Task<Void, Never>?
}

/// Seconds since this device started: a clock nobody sets.
var clockNow: Double { ProcessInfo.processInfo.systemUptime }

/// A live display. It joins Relay's Panels page as a caption panel does and shows any of the feeds a panel can, with a
/// phone's, tablet's or TV's room for them.
@MainActor
final class Live: ObservableObject {
    enum Link: Equatable {
        case searching, open
        case away(LocalizedStringResource)
    }

    struct Talking: Equatable {
        var feed: String
        var words: String
        var held: Bool
    }

    private static let every = 30.0
    private static let again = 8.0
    private static let pinTries = 5

    @Published private(set) var link = Link.searching
    @Published private(set) var name = ""
    @Published private(set) var offers = Json(nil)
    @Published private(set) var allowed = Allowed()
    @Published private(set) var feeds: [Feed]
    @Published private(set) var paging = Paging()
    @Published private(set) var said: [String: String] = [:]
    @Published private(set) var meter = 0
    @Published private(set) var notices: [Notice] = []
    @Published private(set) var isLocked = false
    @Published private(set) var problem: LocalizedStringResource?
    @Published private(set) var talking: Talking?
    @Published var isChoosing = false { didSet { problem = nil } }
    @Published var scale: Double { didSet { settings.scale = scale } }

    private(set) var relay: RelayServer
    let makePlayer: @MainActor () -> Player
    private let settings: Settings
    private let id: String
    private let askViewer: @MainActor () async -> Int?
    /// Relay has not answered for a while, and may have moved.
    private let missing: @MainActor () -> Void
    private let hour24: Bool

    private var channels: [String: Channel] = [:]
    private var working: [Task<Void, Never>] = []
    private var checking: Task<Void, Never>?
    private var pagingTask: Task<Void, Never>?
    private var pagingLink: PagingLink?
    private var knownPages: Set<String>?
    private var pressing: Set<String> = []
    private var clearing: [String: Task<Void, Never>] = [:]
    private var lock = Lock()
    private var openUntil = 0.0
    private var wrong = 0
    private var waitUntil = 0.0
    private var touchedAt = clockNow
    private var misses = 0
    private var pagingMisses = 0
    private var sound: AVAudioPlayer?
    #if os(iOS)
    private var talker: Talker?
    #endif

    init(_ relay: RelayServer, _ settings: Settings, makePlayer: @escaping @MainActor () -> Player, askViewer: @escaping @MainActor () async -> Int?,
         missing: @escaping @MainActor () -> Void) {
        self.relay = relay
        self.settings = settings
        self.makePlayer = makePlayer
        self.askViewer = askViewer
        self.missing = missing
        id = settings.panel
        feeds = readFeeds(Json(data: settings.feeds ?? Data("[]".utf8)))
        scale = settings.scale
        let hours = DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .current) ?? ""
        hour24 = !hours.contains("a")
        if let policy = settings.policy { lock = Lock(Json(data: policy)) }
        isLocked = lock.locked
        isChoosing = feeds.isEmpty
    }

    // MARK: - coming and going

    func start() {
        guard working.isEmpty else { return }
        checkInNow()
        working = [
            Task { [weak self] in await self?.followEvents() },
            Task { [weak self] in await self?.followOffers() },
            Task { [weak self] in
                while !Task.isCancelled {
                    self?.tick()
                    try? await Task.sleep(for: .seconds(1))
                }
            },
        ]
        follow()
    }

    func stop() {
        letGo()
        checking?.cancel()
        checking = nil
        working.forEach { $0.cancel() }
        working = []
        for channel in channels.values { channel.task?.cancel() }
        channels = [:]
        pagingTask?.cancel()
        pagingTask = nil
        pagingLink?.close()
        pagingLink = nil
        notices = []
    }

    private func tick() {
        let now = clockNow
        notices.removeAll { $0.until <= now }
        if lock.locked, !isLocked, now >= openUntil {
            isLocked = true
            isChoosing = feeds.isEmpty
        }
    }

    func touched() {
        touchedAt = clockNow
        if lock.locked, !isLocked { openUntil = touchedAt + lock.openFor }
    }

    private func url(_ path: String, port: Int? = nil) -> URL? {
        (port ?? relay.viewer).flatMap { Address(host: relay.address.host, port: $0).url(path) }
    }

    // MARK: - Relay's Panels page

    private func checkInNow(after wait: Double = 0) {
        checking?.cancel()
        checking = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            while !Task.isCancelled {
                guard let isIn = await self?.checkIn(), !Task.isCancelled else { return }
                try? await Task.sleep(for: .seconds(isIn ? Self.every : Self.again))
            }
        }
    }

    /// True once Relay has it.
    private func checkIn() async -> Bool {
        var ports = relay.viewer.map { [$0] } ?? []
        if ports.isEmpty || misses >= 3 {
            // Relay says where its live pages are; an older one, or one with Signage off, is looked for where it usually is.
            if let told = await askViewer() { ports.append(told) }
            ports += [relay.address.port, 80, 8080]
        }
        if Task.isCancelled { return false }
        var tried = Set<Int>()
        var why: LocalizedStringResource = "Relay is offline or this device is not connected"
        for port in ports where tried.insert(port).inserted {
            guard let to = url("/api/panels/checkin", port: port) else { continue }
            let rev = settings.feedRev
            let body = RelaySignage.checkIn(id: id, name: UIDevice.current.name, version: Model.version, feeds: feeds, rev: rev,
                                            uptime: clockNow, idle: clockNow - touchedAt)
            let reply = try? await Http.post(to, body)
            if Task.isCancelled { return false }
            guard let reply else { continue }
            let answer = Json(data: reply.body)
            guard reply.status == 200, answer["ok"].isTrue else {
                if reply.status == 421 { why = "Relay does not answer to this name. Use its IP address." }
                if [409, 429, 503].contains(reply.status) { why = "Relay has no room for another display" }
                continue
            }
            misses = 0
            if relay.viewer != port {
                relay.viewer = port
                settings.moved(to: relay)
            }
            link = .open
            name = answer["name"].text
            allow(Allowed(answer["service"]))
            take(policy: answer["policy"])
            if answer["set_feed"].exists { take(set: answer["set_feed"]) }
            follow()
            return true
        }
        misses += 1
        // One lost message is not worth telling anyone about.
        if misses > 1 || link == .searching { link = .away(why) }
        if misses >= 3 { missing() }
        return false
    }

    private func followEvents() async {
        while !Task.isCancelled {
            guard link == .open, let url = url("/api/panels/\(id)/events") else {
                try? await Task.sleep(for: .seconds(1))
                continue
            }
            let reader = Held(EventReader())
            for await event in Flow.open(url, read: { data in reader.with { $0.read(data) } }) {
                switch event {
                case .status(let status): if status == 404 { checkInNow() }
                case .item(let message): take(event: message)
                }
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private func take(event: Json) {
        switch event["type"].text {
        case "set_feed": take(set: event)
        case "service_mode": allow(Allowed(event))
        case "panel_policy": take(policy: event)
        case "reboot":
            // Restart on the Panels page: an app cannot restart its device, so every connection starts afresh.
            Task {
                stop()
                start()
            }
        case "alert", "alert_end", "message", "message_end":
            let before = notices.count
            notices = readNotice(notices, event, now: clockNow)
            if notices.count > before, let new = notices.last, let tune = Tune.of(new.level) { play(tune) }
        default: break
        }
    }

    private func allow(_ now: Allowed) {
        guard now != allowed else { return }
        let sees = now.showsService != allowed.showsService
        allowed = now
        // What Relay would not show before, it may now.
        if sees { for query in channels.keys where query.hasPrefix("stream=service") { drop(query) } }
        follow()
    }

    /// The operator chose what this shows, on the Panels page.
    private func take(set: Json) {
        guard let rev = set["rev"].number.map({ Int($0) }), rev != settings.feedRev else { return }
        settings.feedRev = rev
        show(readFeeds(set["feeds"]))
        isChoosing = feeds.isEmpty
        checkInNow()
    }

    private func take(policy: Json) {
        guard policy.exists else { return }
        let now = Lock(policy)
        if now == lock { return }
        settings.policy = policy.data
        lock = now
        isLocked = now.locked
        if isLocked, !feeds.isEmpty { isChoosing = false }
    }

    private func followOffers() async {
        while !Task.isCancelled {
            if let url = url("/api/targets?whole=1"), let reply = try? await Http.get(url), reply.status == 200, !Task.isCancelled {
                let now = Json(data: reply.body)
                if now != offers {
                    offers = now
                    follow()
                }
            }
            try? await Task.sleep(for: .seconds(offers.exists ? 10 : 2.5))
        }
    }

    // MARK: - the feeds

    private func show(_ now: [Feed]) {
        feeds = now
        settings.feeds = Json(now.map(\.raw.fields)).data
        follow()
    }

    func isShown(_ feed: Feed) -> Bool { feeds.contains { $0.id == feed.id } }

    func toggle(_ feed: Feed) {
        guard !isLocked else { return }
        show(isShown(feed) ? feeds.filter { $0.id != feed.id } : feeds + [feed])
        // Ticking three feeds is one change to tell Relay about.
        checkInNow(after: 1.5)
    }

    var canTalk: Bool {
        #if os(iOS)
        true
        #else
        false
        #endif
    }

    /// The stream a feed reads now; nil when it reads none.
    func channel(_ feed: Feed) -> Channel? { resolved(feed, offers).feed.query.flatMap { channels[$0] } }

    func around(_ feed: Feed) -> Around {
        Around(offers: offers, allowed: allowed, paging: paging, said: said, meter: meter, hour24: hour24)
    }

    /// One reader for each stream the feeds need, and none for one they do not.
    private func follow() {
        guard !working.isEmpty, relay.viewer != nil else { return }
        let wanted = Set(feeds.compactMap { resolved($0, offers).feed.query })
        for query in channels.keys where !wanted.contains(query) { drop(query) }
        var added = false
        for query in wanted where channels[query] == nil {
            let channel = Channel()
            channel.task = Task { [weak self, weak channel] in
                while !Task.isCancelled, let self, let channel { await self.read(query, channel) }
            }
            channels[query] = channel
            added = true
        }
        if added { objectWillChange.send() }
        let pages = feeds.contains { $0.stream == "paging" }
        if pages, pagingTask == nil {
            knownPages = nil
            pagingTask = Task { [weak self] in
                while !Task.isCancelled {
                    await self?.askPaging()
                    try? await Task.sleep(for: .seconds(5))
                }
            }
        } else if !pages, let task = pagingTask {
            task.cancel()
            pagingTask = nil
            // Names are not kept where nobody asked for them.
            paging = Paging()
        }
    }

    private func drop(_ query: String) {
        channels[query]?.task?.cancel()
        channels[query] = nil
    }

    /// Reads a stream until it ends, and waits before the next try.
    private func read(_ query: String, _ channel: Channel) async {
        var wait = 1.0
        var last: String?
        while !Task.isCancelled {
            let from = query.hasPrefix("stream=trans") ? last.map { "&last_id=\($0)" } ?? "" : ""
            guard let url = url("/stream?\(query)&panel=\(id)\(from)") else { return }
            let reader = Held(EventReader())
            var refused = false
            for await event in Flow.open(url, read: { data in reader.with { $0.read(data) } }) {
                if Task.isCancelled { return }
                switch event {
                case .status(let status):
                    refused = (400...499).contains(status)
                    if status == 200 { channel.heard.link = .open }
                case .item(let message):
                    wait = 1
                    channel.heard.read(message, now: clockNow)
                }
            }
            if Task.isCancelled { return }
            last = reader.with { $0.last } ?? last
            if channel.heard.link == .open { channel.heard.seen = clockNow }
            channel.heard.link = refused ? .refused : .lost
            // An unknown display is refused some feeds: being known again comes first.
            try? await Task.sleep(for: .seconds(refused ? 5 : wait))
            wait = min(wait * 2, 30)
        }
    }

    // MARK: - presses

    func press(_ act: Act, _ feed: Feed) {
        touched()
        var path = "", body: [String: Any] = [:]
        switch act {
        case .nextMeter:
            meter += 1
            return
        case .pairAgain:
            pagingLink?.forget()
            paging = Paging()
            Task { await askPaging() }
            return
        case .page(let kid): return page("page", ["kid": kid])
        case .arrived(let page): return self.page("arrived", ["page": page])
        case .button(let page, let button):
            path = "/api/panels/\(id)/" + (page.map { "pages/\(part($0))/" } ?? "buttons/") + part(button)
            body = ["key": allowed.buttonKey ?? ""]
        case .alert(let button):
            path = "/api/alerts/\(part(button))/send"
            body = ["panel": id]
        case .service(let action, _):
            path = "/api/panels/\(id)/service/\(action)"
            body = ["key": allowed.controlKey ?? "", "type": feed.raw["service_type"].id]
        }
        guard pressing.insert(feed.id).inserted, let url = url(path) else { return }
        say("Sending…", feed.id, stays: true)
        Task {
            let reply = try? await Http.post(url, body)
            pressing.remove(feed.id)
            say(pressWords(status: reply?.status ?? 0, error: reply.map { Json(data: $0.body)["error"].text } ?? ""), feed.id)
        }
    }

    private func part(_ text: String) -> String { text.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "" }

    /// How a press went, for a few seconds.
    private func say(_ words: String, _ feed: String, stays: Bool = false) {
        clearing[feed]?.cancel()
        said[feed] = words.isEmpty ? nil : words
        if stays || words.isEmpty { return }
        clearing[feed] = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            if !Task.isCancelled { self?.said[feed] = nil }
        }
    }

    // MARK: - parent paging

    private func openPaging() -> PagingLink {
        if let pagingLink { return pagingLink }
        let settings = settings
        let made = PagingLink(settings.paging) { kept in Task { @MainActor in settings.paging = kept } }
        pagingLink = made
        return made
    }

    private func askPaging() async {
        guard offers.exists else { return }
        guard let port = offers["paging"]["port"].number.map({ Int($0) }) else {
            paging = Paging(phase: .notOffered)
            return
        }
        let link = openPaging()
        let answer = await link.post(relay.address.host, port, "/paging/_panel/state", ["panel": id, "whole": true])
        if Task.isCancelled { return }
        if case .answered(200, _) = answer { pagingMisses = 0 } else { pagingMisses += 1 }
        switch answer {
        case .changed: paging = Paging(phase: .changed)
        case .answered(200, let state):
            switch state["state"].text {
            case "pair": paging = Paging(phase: .pair, code: link.code)
            case "no_room":
                link.paired()
                paging = Paging(phase: .noRoom)
            case "ok":
                link.paired()
                let now = Paging(phase: .ok, state: state)
                if let knownPages, !now.pages.isSubset(of: knownPages) { play(.page) }
                knownPages = now.pages
                paging = now
            default: paging = Paging(phase: .unreachable)
            }
        case .answered, .unreachable:
            // The list stays for one missed answer.
            if pagingMisses > 1 || paging.phase != .ok { paging = Paging(phase: .unreachable) }
        }
    }

    private func page(_ what: String, _ body: [String: Any]) {
        guard pressing.insert("paging").inserted, let port = offers["paging"]["port"].number else { return }
        say("Sending…", "paging", stays: true)
        Task {
            let link = openPaging()
            let answer = await link.post(relay.address.host, Int(port), "/paging/_panel/\(what)", body.merging(["panel": id]) { a, _ in a })
            pressing.remove("paging")
            switch answer {
            case .answered(200, _): say("", "paging")
            case .answered(_, let why): say(why["error"].text.isEmpty ? "Relay refused" : why["error"].text, "paging")
            case .changed, .unreachable: say("Relay did not answer", "paging")
            }
            await askPaging()
        }
    }

    // MARK: - alerts and messages

    func close(_ notice: Notice) {
        touched()
        notices.removeAll { $0 == notice }
        guard notice.isAlert, let url = url("/api/alerts/ack") else { return }
        let body = ["id": notice.id, "panel": id]
        Task {
            // Whoever called is waiting to hear that someone saw it.
            for _ in 0..<5 {
                if let reply = try? await Http.post(url, body), reply.status < 500 { return }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func play(_ tune: Tune) {
        sound = try? AVAudioPlayer(data: tune.wav)
        sound?.play()
    }

    // MARK: - the lock

    var hasLockPin: Bool { !lock.pin.isEmpty }

    func unlock(_ typed: String) {
        touched()
        if clockNow < waitUntil {
            problem = "Too many tries. Wait a minute."
        } else if hasLockPin, typed == lock.pin {
            wrong = 0
            problem = nil
            openUntil = clockNow + lock.openFor
            isLocked = false
        } else {
            wrong += 1
            if wrong % Self.pinTries == 0 { waitUntil = clockNow + 60 }
            problem = "That is not the PIN."
        }
    }

    // MARK: - talking

    #if os(iOS)
    func hold(_ feed: Feed) {
        touched()
        guard talking?.held != true else { return }
        guard let key = allowed.talkKey, let url = url("/talkback/_panel/talk") else {
            talking = Talking(feed: feed.id, words: "This display may not talk. Allow it on Relay's Panels page.", held: false)
            return
        }
        talking = Talking(feed: feed.id, words: "Starting…", held: true)
        let headers = ["x-panel": id, "x-talk-key": key, "x-talk-id": randomHex(), "x-talk-lane": feed.raw["lane"].text]
        let talker = Talker(url, headers) { [weak self] words, over in
            guard let self, talking?.feed == feed.id else { return }
            talking = Talking(feed: feed.id, words: words, held: !over && talking?.held == true)
            if over { self.talker = nil }
        }
        self.talker = talker
        talker.start()
    }

    func letGo() {
        talking?.held = false
        talker?.letGo()
    }
    #else
    func letGo() {}
    #endif
}

#if os(iOS)
/// Sends what is said while a button is held.
@MainActor
private final class Talker {
    private let url: URL
    private let headers: [String: String]
    private let say: (String, Bool) -> Void
    private let engine = AVAudioEngine()
    private let queue = Held(TalkQueue())
    private var isOver = false

    init(_ url: URL, _ headers: [String: String], say: @escaping (String, Bool) -> Void) {
        self.url = url
        self.headers = headers
        self.say = say
    }

    func start() {
        Task {
            guard await AVAudioApplication.requestRecordPermission() else { return end("Allow the microphone for Relay Signage in Settings") }
            // Let go while the question was up.
            if queue.with({ $0.released }) { return end("Hold the button and talk") }
            do {
                try listen()
            } catch {
                NSLog("the microphone could not be opened: \(error)")
                return end("No microphone")
            }
            say("Talking", false)
            await send()
        }
    }

    func letGo() {
        queue.with { $0.letGo() }
        quiet()
    }

    private func listen() throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.playAndRecord, options: [.defaultToSpeaker, .allowBluetoothHFP])
        try session.setActive(true)
        let input = engine.inputNode, format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw CocoaError(.featureUnsupported) }
        let queue = queue
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { @Sendable buffer, _ in
            guard let samples = buffer.floatChannelData?[0] else { return }
            // One microphone is enough: the first channel.
            let pcm = (0..<Int(buffer.frameLength)).map { Int16(max(-1, min(1, samples[$0 * buffer.stride])) * 32_767) }
            let lane = toLane(pcm, rate: Int(buffer.format.sampleRate), channels: 1)
            queue.with { $0.hear(lane) }
        }
        try engine.start()
    }

    private func quiet() {
        guard engine.isRunning else { return }
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        try? AVAudioSession.sharedInstance().setCategory(.playback)
    }

    /// One piece at a time, in order: Relay refuses a press with a gap in it.
    private func send() async {
        while !isOver {
            if queue.with({ $0.isEmpty }) { return end("Hold the button and talk") }
            if queue.with({ $0.isTooSlow }) { return end("Not sent: the network is too slow") }
            guard let piece = queue.with({ $0.next() }) else {
                try? await Task.sleep(for: .milliseconds(20))
                continue
            }
            var request = URLRequest(url: url)
            request.httpMethod = "POST"
            request.timeoutInterval = 4
            for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
            request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
            request.setValue("\(piece.seq)", forHTTPHeaderField: "x-talk-seq")
            if piece.end { request.setValue("1", forHTTPHeaderField: "x-talk-end") }
            // Every iPhone and iPad is little-endian, as Relay wants it.
            request.httpBody = piece.pcm.withUnsafeBytes { Data($0) }
            let answer = try? await Http.session.data(for: request)
            let status = (answer?.1 as? HTTPURLResponse)?.statusCode ?? 0
            if let words = talkWords(status: status, error: answer.map { Json(data: $0.0)["code"].text } ?? "") { return end(words) }
            if piece.end { return end("Sent") }
        }
    }

    private func end(_ words: String) {
        isOver = true
        quiet()
        say(words, true)
    }
}
#endif
