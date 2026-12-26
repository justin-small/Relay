import Foundation

// How a live display's messages come over the network, and how its feeds share the screen. The parts that decide are plain
// functions, tested on their own; `Flow` is the one with a connection in it.

/// Relay's event stream: a `data:` line for each message, and an `id:` line before some.
struct EventReader {
    private static let most = 4 * 1024 * 1024
    private var rest = Data()
    /// Where to carry on from after a break.
    private(set) var last: String?

    mutating func read(_ data: Data) -> [Json] {
        rest.append(data)
        var out: [Json] = []
        var from = rest.startIndex
        while let end = rest[from...].firstIndex(of: 0x0A) {
            let line = rest[from..<end]
            from = rest.index(after: end)
            if line.starts(with: Data("data:".utf8)) {
                out.append(Json(data: Data(line.dropFirst(5))))
            } else if line.starts(with: Data("id:".utf8)) {
                last = String(decoding: line.dropFirst(3), as: UTF8.self).trimmingCharacters(in: .whitespaces)
            }
        }
        rest = Data(rest[from...])
        if rest.count > Self.most { rest = Data() }
        return out.filter(\.exists)
    }
}

/// The pictures of a camera, sent one after another as the parts of one endless answer.
struct PictureReader {
    private static let most = 32 * 1024 * 1024
    private var rest = Data()

    mutating func read(_ data: Data) -> [Data] {
        rest.append(data)
        var out: [Data] = []
        while let head = rest.range(of: Data("\r\n\r\n".utf8)) {
            let lines = String(decoding: rest[rest.startIndex..<head.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
            let length = lines.first { $0.lowercased().hasPrefix("content-length:") }.flatMap { Int($0.dropFirst(15).trimmingCharacters(in: .whitespaces)) }
            guard let length, (0...Self.most).contains(length) else {
                rest = Data(rest[head.upperBound...])
                continue
            }
            guard rest.distance(from: head.upperBound, to: rest.endIndex) >= length else { break }
            let end = rest.index(head.upperBound, offsetBy: length)
            out.append(Data(rest[head.upperBound..<end]))
            rest = Data(rest[end...])
        }
        if rest.count > Self.most + 4096 { rest = Data() }
        return out
    }
}

/// How many columns `count` feeds take in a space, and how tall each row is. Rows that would be too low to read are given
/// their room and the whole scrolls.
func arrange(_ count: Int, width: Double, height: Double, least: (width: Double, height: Double)) -> (columns: Int, row: Double) {
    guard count > 1, width > 0, height > 0 else { return (1, max(height, 0)) }
    var best = (columns: 1, row: 0.0)
    var largest = 0.0
    for columns in 1...count {
        let across = width / Double(columns)
        if columns > 1, across < least.width { break }
        let row = height / Double((count + columns - 1) / columns)
        // The size of a 16:9 picture in it.
        let size = min(across, row * 16 / 9)
        // Nearly as large either way: side by side, which leaves lists their height.
        if size >= largest * 0.8 { best = (columns, row) }
        largest = max(largest, size)
    }
    return (best.columns, max(best.row, least.height))
}

/// What this display tells Relay about itself every half minute.
func checkIn(id: String, name: String, version: String, feeds: [Feed], rev: Int, uptime: Double, idle: Double) -> [String: Any] {
    ["id": id, "name": String(name.prefix(40)), "version": String(version.prefix(32)), "board": "signage-app", "panes": reportedFeeds, "scripts": [String](),
     "feeds": feeds.prefix(reportedFeeds).map(\.raw.fields), "feed_rev": rev, "uptime_s": Int(uptime), "idle_s": Int(idle)]
}

enum Tune {
    case page, attention, urgent

    static func of(_ level: Notice.Level) -> Tune? { level == .info ? nil : level == .attention ? .attention : .urgent }

    var notes: [Double] {
        switch self {
        case .page: [660, 880]
        case .attention: [880, 880]
        case .urgent: [1320, 1320, 1320]
        }
    }

    /// The notes as a sound file.
    var wav: Data {
        let rate = 24_000.0, note = Int(rate * 0.16), gap = Int(rate * 0.06)
        var pcm: [Int16] = []
        for hz in notes {
            // Each note swells and fades, so it does not click.
            pcm += (0..<note).map { i in Int16(sin(2 * .pi * hz * Double(i) / rate) * sin(.pi * Double(i) / Double(note)) * 20_000) }
            pcm += [Int16](repeating: 0, count: gap)
        }
        func bytes<T: FixedWidthInteger>(_ n: T) -> Data { withUnsafeBytes(of: n.littleEndian) { Data($0) } }
        let size = UInt32(pcm.count * 2)
        var out = Data("RIFF".utf8) + bytes(size + 36) + Data("WAVEfmt ".utf8)
        out += bytes(UInt32(16)) + bytes(UInt16(1)) + bytes(UInt16(1)) + bytes(UInt32(rate)) + bytes(UInt32(rate * 2)) + bytes(UInt16(2)) + bytes(UInt16(16))
        out += Data("data".utf8) + bytes(size)
        for sample in pcm { out += bytes(sample) }
        return out
    }
}

/// An answer that goes on for as long as both sides like.
enum Flow {
    enum Event<Item: Sendable>: Sendable {
        case status(Int)
        case item(Item)
    }

    /// What comes from `url`, taken apart by `read`. It ends when Relay goes away or says nothing for `silence` seconds.
    static func open<Item: Sendable>(_ url: URL, silence: Double = 45, keep: AsyncStream<Event<Item>>.Continuation.BufferingPolicy = .unbounded,
                                     read: @escaping @Sendable (Data) -> [Item]) -> AsyncStream<Event<Item>> {
        AsyncStream(bufferingPolicy: keep) { out in
            let config = URLSessionConfiguration.ephemeral
            config.timeoutIntervalForRequest = silence
            config.requestCachePolicy = .reloadIgnoringLocalCacheData
            config.urlCache = nil
            config.httpCookieStorage = nil
            let session = URLSession(configuration: config, delegate: Reader(out, read), delegateQueue: nil)
            let task = session.dataTask(with: url)
            out.onTermination = { _ in session.invalidateAndCancel() }
            task.resume()
        }
    }

    private final class Reader<Item: Sendable>: NSObject, URLSessionDataDelegate, Sendable {
        private let out: AsyncStream<Event<Item>>.Continuation
        private let read: @Sendable (Data) -> [Item]

        init(_ out: AsyncStream<Event<Item>>.Continuation, _ read: @escaping @Sendable (Data) -> [Item]) {
            self.out = out
            self.read = read
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse) async -> URLSession.ResponseDisposition {
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            out.yield(.status(status))
            return status == 200 ? .allow : .cancel
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            for item in read(data) { out.yield(.item(item)) }
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) { out.finish() }

        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest) async -> URLRequest? { nil }
    }
}

/// Lets a reader with state be used from the session's queue, which calls it one piece at a time.
final class Held<State>: @unchecked Sendable {
    private let lock = NSLock()
    private var state: State

    init(_ state: State) { self.state = state }

    func with<Out>(_ use: (inout State) -> Out) -> Out { lock.withLock { use(&state) } }
}
