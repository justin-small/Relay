import Foundation

// What Relay tells a screen to play, and which of it comes next: the decisions of Relay's own player script
// (`app/modules/signage/static/player.js`), for Apple TV, which cannot run it.

struct Item: Equatable {
    enum Kind: Equatable {
        case image, video
        case countdown(heading: String, zero: String, target: Int64)
        /// A web page, or something newer than this app.
        case other
    }

    var id: String
    var number: Int?
    var kind: Kind
    var url: String
    var label: String
    var seconds: Double
    var fades: Bool
    var fills: Bool
    var from: String
    var until: String

    init?(_ raw: Any?) {
        guard let raw = raw as? [String: Any] else { return nil }
        number = (raw["id"] as? NSNumber)?.intValue
        url = raw["url"] as? String ?? ""
        id = raw["id"].map { "\($0)" } ?? url
        label = raw["label"] as? String ?? ""
        seconds = (raw["duration_s"] as? NSNumber)?.doubleValue ?? 0
        fades = raw["transition"] as? String == "fade"
        fills = raw["fit"] as? String == "fill"
        from = raw["start_date"] as? String ?? ""
        until = raw["end_date"] as? String ?? ""
        switch raw["type"] as? String {
        case "image": kind = .image
        case "video": kind = .video
        case "countdown":
            guard let target = (raw["target_ms"] as? NSNumber)?.int64Value else { return nil }
            kind = .countdown(heading: raw["heading"] as? String ?? "", zero: raw["zero_text"] as? String ?? "", target: target)
        default: kind = .other
        }
    }
}

struct Takeover: Equatable {
    var id: String
    var number: Int?
    /// Nil for a live view, which is a web page.
    var item: Item?
    var once: Bool
    var seconds: Double
    var until: Int64?

    init?(_ raw: Any?) {
        guard let raw = raw as? [String: Any], let named = raw["id"], !(named is NSNull) else { return nil }
        id = "\(named)"
        number = (named as? NSNumber)?.intValue
        item = raw["kind"] as? String == "live" ? nil : Item(raw["item"])
        once = raw["mode"] as? String == "once"
        seconds = (raw["seconds"] as? NSNumber)?.doubleValue ?? 0
        until = (raw["until"] as? String).flatMap(readTime)
    }
}

/// An ISO time, with or without parts of a second and a zone (Relay writes UTC).
func readTime(_ text: String) -> Int64? {
    let zoned = text.hasSuffix("Z") || text.dropFirst(10).contains { $0 == "+" || $0 == "-" } ? text : text + "Z"
    let plain = Date.ISO8601FormatStyle()
    let date = (try? plain.parse(zoned)) ?? (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(zoned))
    return date.map(millis)
}

struct Reel: Equatable {
    var items: [Item] = []
    var today = ""
    var offsetMinutes: Int?
    var serverTime: Int64?
    var sound = false
    var turn = 0
    var banner: String?
    var takeover: Takeover?
    /// The screen shows a board, which is a web page.
    var isBoard = false
    var isGone = false

    init() {}

    init?(_ data: Data) {
        guard let raw = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        if raw["gone"] as? Bool == true {
            isGone = true
            return
        }
        let screen = raw["screen"] as? [String: Any]
        items = (raw["items"] as? [Any] ?? []).compactMap(Item.init)
        today = raw["today"] as? String ?? ""
        offsetMinutes = (raw["utc_offset_min"] as? NSNumber)?.intValue
        serverTime = (raw["server_time"] as? NSNumber)?.int64Value
        sound = screen?["sound"] as? Bool ?? false
        let asked = (screen?["rotation"] as? NSNumber)?.intValue ?? 0
        turn = [90, 180, 270].contains(asked) ? asked : 0
        if let said = raw["banner"] as? [String: Any], let text = said["text"] as? String, !text.isEmpty {
            let count = (said["count"] as? NSNumber)?.intValue ?? 1
            banner = count > 1 ? "\(text)  (+\(count - 1) more)" : text
        }
        takeover = Takeover(raw["takeover"])
        isBoard = raw["board"] is [String: Any]
    }

    /// The date in Relay's zone, never this device's. Relay's own date covers the time until a day turns while it is away.
    func day(at now: Int64) -> String {
        guard offsetMinutes != nil || today.isEmpty else { return today }
        let there = Date(timeIntervalSince1970: Double(now) / 1000 + Double(offsetMinutes ?? 0) * 60)
        return max(today, there.formatted(Date.ISO8601FormatStyle(timeZone: .gmt).year().month().day()))
    }

    /// The items that may play at `now`, by Relay's clock.
    func playable(at now: Int64) -> [Int] {
        let day = day(at: now)
        return items.indices.filter { at in
            let item = items[at]
            switch item.kind {
            case .other: return false
            // A countdown with nothing to say at zero is over when it gets there.
            case .countdown(_, let zero, let target): if zero.isEmpty, target <= now { return false }
            default: break
            }
            return (item.from.isEmpty || item.from <= day) && (item.until.isEmpty || day <= item.until)
        }
    }

    /// The item after the one at `index`, round to the first again.
    func next(after index: Int, at now: Int64) -> Int? {
        let order = playable(at: now)
        return order.first { $0 > index } ?? order.first
    }

    /// Something is meant to be shown, and all of it is of a kind Apple TV cannot show.
    var onlyWeb: Bool { isBoard || (!items.isEmpty && items.allSatisfy { $0.kind == .other }) }
}

/// "1 day 2:03:04", as Relay's player writes it.
func clockText(_ left: Int64) -> String {
    let all = left <= 0 ? 0 : (left + 999) / 1000
    let days = all / 86400
    let hours = all / 3600 % 24
    let tail = String(format: "%02d:%02d", all / 60 % 60, all % 60)
    return (days > 0 ? "\(days) \(days == 1 ? "day" : "days") " : "") + (days > 0 || hours > 0 ? "\(hours):" : "") + tail
}
