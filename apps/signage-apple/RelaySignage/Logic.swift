import Foundation
import Network

// Decisions with no screen or network in them, so they are tested on their own (`RelaySignageTests`).
// The Android app makes the same ones in its `Logic.kt`.

let defaultPort = 8090

struct Address: Equatable, Hashable, Codable {
    var host: String
    var port: Int

    /// An IPv6 address is written in brackets in a link.
    var base: String { "http://\(host.contains(":") ? "[\(host)]" : host):\(port)" }

    func url(_ path: String) -> URL? { URL(string: base + path) }

    /// Whether a proxy request for `host` and `port` is for this Relay.
    func isAt(_ other: String, _ otherPort: Int) -> Bool {
        guard port == otherPort else { return false }
        if let mine = IPv6Address(host), let theirs = IPv6Address(other) { return mine.rawValue == theirs.rawValue }
        return host.lowercased() == other.lowercased()
    }
}

struct RelayServer: Equatable, Hashable, Codable {
    var name: String
    var address: Address
    /// The install's own id, when it was found on the network: it stays the same at another address.
    var id: String
    /// The port of its caption pages, which a live display uses, once it is known.
    var viewer: Int?
}

/// An address as someone types or pastes it: a name or IP, perhaps with a scheme, a port or a path.
func readAddress(_ typed: String) -> Address? {
    var text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    if let scheme = text.range(of: "://") { text = String(text[scheme.upperBound...]) }
    text = text.prefix { $0 != "/" }.trimmingCharacters(in: .whitespaces)
    let host: String
    var port: String?
    if text.hasPrefix("[") {
        guard let end = text.firstIndex(of: "]") else { return nil }
        host = String(text[text.index(after: text.startIndex)..<end])
        let rest = text[text.index(after: end)...]
        if !rest.isEmpty {
            guard rest.hasPrefix(":") else { return nil }
            port = String(rest.dropFirst())
        }
        guard IPv6Address(host) != nil else { return nil }
    } else {
        let parts = text.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count <= 2, let name = parts.first else { return nil }
        host = String(name)
        port = parts.count == 2 ? String(parts[1]) : nil
        let allowed = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_")
        let named = !host.isEmpty && host.count <= 253 && host.split(separator: ".", omittingEmptySubsequences: false)
            .allSatisfy { !$0.isEmpty && $0.allSatisfy(allowed.contains) }
        guard named else { return nil }
    }
    guard let port else { return Address(host: host, port: defaultPort) }
    guard port.allSatisfy({ ("0"..."9").contains($0) }), let number = Int(port), (1...65535).contains(number) else { return nil }
    return Address(host: host, port: number)
}

/// What Relay answers a device's hello with.
enum Hello: Equatable {
    case waiting(code: String)
    case paired(name: String, path: String?)
    /// Relay answered, but not as signage does: the module is off, or Relay is older than this app.
    case noSignage
    /// Relay answers only to its own addresses and names, and this was not one of them.
    case wrongName
    case busy
    case unreachable
}

private func object(_ data: Data) -> [String: Any]? {
    (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
}

func readHello(status: Int, body: Data) -> Hello {
    if status == 503 { return .busy }
    if status == 421 { return .wrongName }
    guard status == 200, let said = object(body) else { return .noSignage }
    switch said["status"] as? String {
    case "waiting":
        guard let code = said["code"] as? String, (4...12).contains(code.count) else { return .noSignage }
        return .waiting(code: code)
    case "paired":
        let path = (said["path"] as? String).flatMap { isScreenPath($0) ? $0 : nil }
        return .paired(name: said["name"] as? String ?? "", path: path)
    default:
        return .noSignage
    }
}

func isScreenPath(_ path: String) -> Bool {
    path.wholeMatch(of: #//signage/[a-z0-9]([a-z0-9-]{0,46}[a-z0-9])?/#) != nil
}

/// A code in two halves, easier to read across a room.
func spaced(_ code: String) -> String {
    let half = (code.count + 1) / 2
    return code.prefix(half) + " " + code.dropFirst(half)
}

let mediaPath = "/signage/_/media/"

func isMediaName(_ name: String) -> Bool { name.wholeMatch(of: #/[0-9a-f]{64}\.[a-z0-9]{2,5}/#) != nil }

/// The uploaded files a screen's state names, in playing order.
func mediaIn(_ state: Data) -> [String] {
    let text = String(decoding: state, as: UTF8.self).replacingOccurrences(of: "\\/", with: "/")
    var out: [String] = []
    for match in text.matches(of: #//signage/_/media/([0-9a-f]{64}\.[a-z0-9]{2,5})/#) {
        let name = String(match.output.1)
        if !out.contains(name) { out.append(name) }
    }
    return out
}

func millis(_ date: Date = Date()) -> Int64 { Int64(date.timeIntervalSince1970 * 1000) }

/// How far Relay's clock is ahead of this device's, in a state just received; nil when it does not say.
func clockAhead(_ state: Data, now: Int64) -> Int64? {
    (object(state)?["server_time"] as? NSNumber).map { $0.int64Value - now }
}

/// A kept state as Relay would say it now. A player takes its clock from `server_time`, so an old one would stop the date
/// and every countdown at the moment it was kept.
func stateNow(_ kept: Data, ahead: Int64, now: Int64) -> Data {
    guard var state = object(kept) else { return kept }
    state["server_time"] = now + ahead
    return (try? JSONSerialization.data(withJSONObject: state)) ?? kept
}

/// Whether a state says nothing new beside the time, with Relay's clock as far ahead as before (give or take two seconds).
func sameState(_ kept: Data, ahead keptAhead: Int64?, _ fresh: Data, ahead: Int64?) -> Bool {
    let clockKept: Bool
    if let keptAhead, let ahead { clockKept = abs(keptAhead - ahead) <= 2000 } else { clockKept = keptAhead == ahead }
    guard clockKept, var a = object(kept), var b = object(fresh) else { return clockKept && kept == fresh }
    a["server_time"] = nil
    b["server_time"] = nil
    return NSDictionary(dictionary: a).isEqual(to: b)
}

/// The first and last byte a `Range` header asks for, in a file of `size` bytes.
func readRange(_ header: String?, size: Int64) -> ClosedRange<Int64>? {
    guard let header = header?.trimmingCharacters(in: .whitespaces), header.hasPrefix("bytes="), !header.contains(",") else { return nil }
    let ends = header.dropFirst(6).split(separator: "-", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
    guard ends.count == 2, size > 0 else { return nil }
    if ends[0].isEmpty {
        guard let last = Int64(ends[1]), last > 0 else { return nil }
        return max(0, size - last)...(size - 1)
    }
    guard let first = Int64(ends[0]), (0..<size).contains(first) else { return nil }
    if ends[1].isEmpty { return first...(size - 1) }
    guard let last = Int64(ends[1]), last >= first else { return nil }
    return first...min(last, size - 1)
}

struct Kept: Equatable {
    var name: String
    var size: Int64
    var used: Date
}

/// Which kept files to delete so that `need` more bytes fit: the longest unused first, and never one the screen plays now.
/// Nil when even that would not make room.
func toDelete(_ kept: [Kept], wanted: Set<String>, need: Int64, free: Int64, keepFree: Int64, cap: Int64) -> [String]? {
    var short = max(need + keepFree - free, kept.reduce(0) { $0 + $1.size } + need - cap)
    var out: [String] = []
    for file in kept.filter({ !wanted.contains($0.name) }).sorted(by: { $0.used < $1.used }) {
        if short <= 0 { break }
        out.append(file.name)
        short -= file.size
    }
    return short <= 0 ? out : nil
}

func isPin(_ text: String) -> Bool { (4...8).contains(text.count) && text.allSatisfy { ("0"..."9").contains($0) } }

/// The first lines of an HTTP request.
struct RequestHead: Equatable {
    var method: String
    var target: String
    var headers: [(name: String, value: String)]

    static func == (a: Self, b: Self) -> Bool { a.bytes == b.bytes }

    var path: String { String(target.prefix { $0 != "?" }) }

    subscript(name: String) -> String? { headers.first { $0.name.caseInsensitiveCompare(name) == .orderedSame }?.value }

    /// Asked for one answer only, so what follows it can be passed on without reading it.
    var once: RequestHead {
        var out = self
        out.headers.removeAll { ["connection", "proxy-connection", "keep-alive"].contains($0.name.lowercased()) }
        out.headers.append(("Connection", "close"))
        return out
    }

    var bytes: Data {
        Data(("\(method) \(target) HTTP/1.1\r\n" + headers.map { "\($0.name): \($0.value)\r\n" }.joined() + "\r\n").utf8)
    }

    /// The head at the start of `data` and how many bytes it took; nil until all of it is there or when it is not HTTP.
    static func read(_ data: Data) -> (head: RequestHead, length: Int)? {
        guard let end = data.range(of: Data("\r\n\r\n".utf8)) else { return nil }
        let lines = String(decoding: data[data.startIndex..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
        let first = lines[0].split(separator: " ")
        guard first.count == 3, first[2].hasPrefix("HTTP/1."), first[1].hasPrefix("/") else { return nil }
        var headers: [(String, String)] = []
        for line in lines.dropFirst() {
            guard let colon = line.firstIndex(of: ":") else { return nil }
            headers.append((String(line[..<colon]), line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)))
        }
        return (RequestHead(method: String(first[0]), target: String(first[1]), headers: headers), data.distance(from: data.startIndex, to: end.upperBound))
    }
}
