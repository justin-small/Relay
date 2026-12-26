#if os(iOS)
import Foundation
import Network

/// Stands between the web view and the network, so that a page opened at Relay's own address is answered from this device while
/// Relay is away. A web view gives an app no other way to answer for an `http` address.
///
/// It is a SOCKS proxy on this device's loopback, and takes only the password the web view was given: other apps can reach
/// the port too. What is not a saved part of the screen's page is passed on unread.
final class Proxy: @unchecked Sendable {
    enum Source: Equatable {
        case screen(Address, path: String)
        case demo

        static let demoAddress = Address(host: "demo.signage.invalid", port: 80)

        var url: URL? {
            switch self {
            case .screen(let address, let path): address.url(path)
            case .demo: Self.demoAddress.url("/index.html")
            }
        }
    }

    let user = UUID().uuidString
    let password = UUID().uuidString
    private let keeper: Keeper
    private let queue = DispatchQueue(label: "proxy")
    private let lock = NSLock()
    private var source: Source?
    private var listener: NWListener?

    init(_ keeper: Keeper) { self.keeper = keeper }

    func serve(_ source: Source?) { lock.withLock { self.source = source } }

    private var serving: Source? { lock.withLock { source } }

    /// The port it listens on, once it does.
    func start() async throws -> NWEndpoint.Port {
        stop()
        let using = NWParameters.tcp
        using.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
        let fresh = try NWListener(using: using)
        lock.withLock { listener = fresh }
        fresh.newConnectionHandler = { [weak self] connection in
            guard let self else { return connection.cancel() }
            Task {
                await self.answer(connection)
                connection.cancel()
            }
        }
        return try await withCheckedThrowingContinuation { done in
            let once = Once()
            fresh.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    guard once.first() else { return }
                    if let port = fresh.port { done.resume(returning: port) } else { done.resume(throwing: URLError(.cannotConnectToHost)) }
                case .failed(let error):
                    if once.first() { done.resume(throwing: error) }
                case .cancelled:
                    if once.first() { done.resume(throwing: CancellationError()) }
                default:
                    break
                }
            }
            fresh.start(queue: queue)
        }
    }

    func stop() {
        lock.withLock {
            listener?.cancel()
            listener = nil
        }
    }

    // MARK: - SOCKS (RFC 1928, with the password of RFC 1929)

    private func answer(_ client: NWConnection) async {
        do {
            try await client.open(queue, within: 5)
            var from = Reader(client)
            guard let (host, port) = try await greet(client, &from) else { return }
            let name = "\(host)".lowercased()
            switch serving {
            case .screen(let address, let path) where address.isAt(name, port):
                try await client.give(Self.accepted)
                try await http(client, &from) { await self.fromRelay(address, path, $0) } otherwise: { address }
            case .demo:
                guard Source.demoAddress.isAt(name, port) else { return try await client.give(Self.refused) }
                try await client.give(Self.accepted)
                try await http(client, &from) { Self.fromBundle($0) } otherwise: { nil }
            default:
                guard let far = NWEndpoint.Port(rawValue: UInt16(port)) else { return }
                let there = NWConnection(host: host, port: far, using: .tcp)
                do {
                    try await there.open(queue, within: 10)
                } catch {
                    there.cancel()
                    return try await client.give(Self.refused)
                }
                try await client.give(Self.accepted)
                try await there.give(from.rest)
                await Self.join(client, there)
            }
        } catch {
            // The web view went away, or the other end did: there is nobody to tell.
        }
    }

    private static let accepted = Data([5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
    private static let refused = Data([5, 5, 0, 1, 0, 0, 0, 0, 0, 0])

    /// Where the web view wants to go; nil when it is not the web view.
    private func greet(_ client: NWConnection, _ from: inout Reader) async throws -> (NWEndpoint.Host, Int)? {
        let hello = try await from.next(2)
        guard hello[0] == 5 else { return nil }
        guard try await from.next(Int(hello[1])).contains(2) else {
            try await client.give(Data([5, 0xFF]))
            return nil
        }
        try await client.give(Data([5, 2]))
        let name = try await from.next(2)
        let user = try await from.next(Int(name[1]))
        let password = try await from.next(Int(try await from.next(1)[0]))
        guard name[0] == 1, user == Array(self.user.utf8), password == Array(self.password.utf8) else {
            try await client.give(Data([1, 1]))
            return nil
        }
        try await client.give(Data([1, 0]))
        let ask = try await from.next(4)
        guard ask[0] == 5, ask[1] == 1 else { return nil }
        let host: NWEndpoint.Host
        switch ask[3] {
        case 1:
            guard let ip = IPv4Address(Data(try await from.next(4))) else { return nil }
            host = .ipv4(ip)
        case 4:
            guard let ip = IPv6Address(Data(try await from.next(16))) else { return nil }
            host = .ipv6(ip)
        case 3:
            let length = Int(try await from.next(1)[0])
            host = NWEndpoint.Host(String(decoding: try await from.next(length), as: UTF8.self))
        default:
            return nil
        }
        let port = try await from.next(2)
        return (host, Int(port[0]) << 8 | Int(port[1]))
    }

    // MARK: - HTTP

    private enum Answer {
        case page(Cache.Page)
        case file(URL)
    }

    /// Answer the requests on one connection. The first that is not for `answers` goes to `otherwise`, with all that follows it.
    private func http(_ client: NWConnection, _ from: inout Reader, answers: (RequestHead) async -> Answer?, otherwise: () -> Address?) async throws {
        while true {
            guard let head = try await from.head() else { return }
            if head.method == "GET", let answer = await answers(head) {
                switch answer {
                case .page(let page): try await Self.send(client, page)
                case .file(let file): try await Self.send(client, file, range: head["Range"])
                }
                continue
            }
            guard let address = otherwise(), let port = NWEndpoint.Port(rawValue: UInt16(address.port)) else {
                return try await client.give(Self.lines("404 Not Found", [("Content-Length", "0")]))
            }
            let relay = NWConnection(host: NWEndpoint.Host(address.host), port: port, using: .tcp)
            do {
                try await relay.open(queue, within: 4)
            } catch {
                relay.cancel()
                return try await client.give(Self.lines("502 Bad Gateway", [("Content-Length", "0"), ("Connection", "close")]))
            }
            try await relay.give(head.once.bytes + from.rest)
            return await Self.join(client, relay)
        }
    }

    private func fromRelay(_ address: Address, _ screen: String, _ head: RequestHead) async -> Answer? {
        let path = head.path
        if path.hasPrefix(mediaPath) { return keeper.cache.media(String(path.dropFirst(mediaPath.count))).map(Answer.file) }
        guard path == screen || path == "/signage/_/player.js" || path.hasPrefix(Keeper.state) else { return nil }
        return await keeper.through(address, head.target).map(Answer.page)
    }

    private static func fromBundle(_ head: RequestHead) -> Answer? {
        let types = ["html": "text/html; charset=utf-8", "js": "text/javascript; charset=utf-8", "png": "image/png"]
        let name = (head.path as NSString).lastPathComponent
        guard let type = types[(name as NSString).pathExtension], let at = Bundle.main.url(forResource: name, withExtension: nil),
              let body = try? Data(contentsOf: at) else { return nil }
        return .page(Cache.Page(type: type, policy: nil, savedAhead: nil, body: body))
    }

    private static func lines(_ status: String, _ headers: [(String, String)]) -> Data {
        Data(("HTTP/1.1 \(status)\r\n" + headers.map { "\($0.0): \($0.1)\r\n" }.joined() + "\r\n").utf8)
    }

    private static func send(_ client: NWConnection, _ page: Cache.Page) async throws {
        var headers = [("Content-Type", page.type), ("Content-Length", String(page.body.count)), ("Cache-Control", "no-store")]
        if let policy = page.policy { headers.append(("Content-Security-Policy", policy)) }
        try await client.give(lines("200 OK", headers) + page.body)
    }

    private static func send(_ client: NWConnection, _ file: URL, range: String?) async throws {
        let from = try FileHandle(forReadingFrom: file)
        defer { try? from.close() }
        let size = Int64(try from.seekToEnd())
        let part = readRange(range, size: size)
        let first = part?.lowerBound ?? 0
        var left = (part?.upperBound ?? size - 1) - first + 1
        let type = switch file.pathExtension {
        case "jpg": "image/jpeg"
        case "mp4": "video/mp4"
        case "webm": "video/webm"
        default: "image/\(file.pathExtension)"
        }
        var headers = [("Content-Type", type), ("Content-Length", String(left)), ("Accept-Ranges", "bytes"), ("Cache-Control", "no-store")]
        if let part { headers.append(("Content-Range", "bytes \(part.lowerBound)-\(part.upperBound)/\(size)")) }
        try await client.give(lines(part == nil ? "200 OK" : "206 Partial Content", headers))
        try from.seek(toOffset: UInt64(first))
        while left > 0 {
            guard let block = try from.read(upToCount: Int(min(left, 256 * 1024))), !block.isEmpty else { throw URLError(.cannotDecodeRawData) }
            left -= Int64(block.count)
            try await client.give(block)
        }
    }

    /// Pass bytes both ways until either end closes.
    private static func join(_ a: NWConnection, _ b: NWConnection) async {
        await withTaskGroup(of: Void.self) { both in
            both.addTask { await pass(a, b) }
            both.addTask { await pass(b, a) }
            await both.next()
            a.cancel()
            b.cancel()
        }
    }

    private static func pass(_ from: NWConnection, _ to: NWConnection) async {
        while let some = try? await from.take() {
            guard (try? await to.give(some)) != nil else { return }
        }
    }
}

/// Reads a connection in the pieces a protocol has.
private struct Reader {
    private static let headMax = 64 * 1024
    private let connection: NWConnection
    private var held = Data()

    init(_ connection: NWConnection) { self.connection = connection }

    /// What was read and not yet used; it is the caller's now.
    var rest: Data {
        mutating get {
            defer { held = Data() }
            return held
        }
    }

    mutating func next(_ count: Int) async throws -> [UInt8] {
        while held.count < count {
            guard let more = try await connection.take() else { throw URLError(.networkConnectionLost) }
            held.append(more)
        }
        defer { held = Data(held.dropFirst(count)) }
        return Array(held.prefix(count))
    }

    /// The next request's head; nil when the other end is done, or does not speak HTTP.
    mutating func head() async throws -> RequestHead? {
        while true {
            if let (head, length) = RequestHead.read(held) {
                held = Data(held.dropFirst(length))
                return head
            }
            guard held.count < Self.headMax, let more = try await connection.take() else { return nil }
            held.append(more)
        }
    }
}

/// True the first time only: a connection may report more than one end.
private final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func first() -> Bool {
        lock.withLock {
            defer { done = true }
            return !done
        }
    }
}

private extension NWConnection {
    func open(_ queue: DispatchQueue, within seconds: Double) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            let once = Once()
            stateUpdateHandler = { state in
                switch state {
                case .ready:
                    if once.first() { done.resume() }
                case .failed(let error), .waiting(let error):
                    if once.first() { done.resume(throwing: error) }
                case .cancelled:
                    if once.first() { done.resume(throwing: CancellationError()) }
                default:
                    break
                }
            }
            queue.asyncAfter(deadline: .now() + seconds) {
                if once.first() { done.resume(throwing: URLError(.timedOut)) }
            }
            start(queue: queue)
        }
    }

    /// The next bytes; nil when there will be no more.
    func take() async throws -> Data? {
        try await withCheckedThrowingContinuation { done in
            receive(minimumIncompleteLength: 1, maximumLength: 256 * 1024) { data, _, ended, error in
                if let data, !data.isEmpty { done.resume(returning: data) }
                else if let error { done.resume(throwing: error) }
                else { done.resume(returning: ended ? nil : Data()) }
            }
        }
    }

    func give(_ data: Data) async throws {
        guard !data.isEmpty else { return }
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            send(content: data, completion: .contentProcessed { error in
                if let error { done.resume(throwing: error) } else { done.resume() }
            })
        }
    }
}
#endif
