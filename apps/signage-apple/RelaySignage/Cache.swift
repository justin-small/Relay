import Foundation

/// What a screen needs to play without Relay: its page, the player script, its last state and the uploaded files.
///
/// On an iPhone or iPad it is kept where only the app deletes it. Apple TV gives apps no such place: the system may empty this
/// folder when it runs short of space and the app is not open, and then the files are fetched again.
final class Cache: @unchecked Sendable {
    struct Page {
        var type: String
        var policy: String?
        var savedAhead: Int64?
        var body: Data
    }

    private struct Head: Codable {
        var type: String
        var policy: String?
        var savedAhead: Int64?
    }

    /// A device with a full disk misbehaves in other ways, so this much is always left.
    private static let keepFree: Int64 = 300 * 1024 * 1024
    private static let cap: Int64 = 4 * 1024 * 1024 * 1024

    private let lock = NSLock()
    private let files = FileManager.default
    private let media: URL
    private let pages: URL

    init(root: URL) {
        media = root.appendingPathComponent("media", isDirectory: true)
        pages = root.appendingPathComponent("pages", isDirectory: true)
        for folder in [media, pages] { try? files.createDirectory(at: folder, withIntermediateDirectories: true) }
        var root = root
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? root.setResourceValues(values)
    }

    static var place: URL {
        #if os(tvOS)
        let folder = FileManager.SearchPathDirectory.cachesDirectory
        #else
        let folder = FileManager.SearchPathDirectory.applicationSupportDirectory
        #endif
        return FileManager.default.urls(for: folder, in: .userDomainMask)[0].appendingPathComponent("screen", isDirectory: true)
    }

    private func file(_ path: String) -> URL {
        let name = path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).replacing(#/[^A-Za-z0-9.-]/#, with: "_")
        return pages.appendingPathComponent(String(name.prefix(120)))
    }

    /// The headers that matter are one line of JSON, the body after it.
    func save(_ path: String, _ page: Page) {
        guard var data = try? JSONEncoder().encode(Head(type: page.type, policy: page.policy, savedAhead: page.savedAhead)) else { return }
        data.append(0x0A)
        data.append(page.body)
        // A full disk: the screen still plays from Relay.
        lock.withLock { try? data.write(to: file(path), options: .atomic) }
    }

    func load(_ path: String) -> Page? {
        guard let all = lock.withLock({ try? Data(contentsOf: file(path)) }), let end = all.firstIndex(of: 0x0A),
              let head = try? JSONDecoder().decode(Head.self, from: all[..<end]) else { return nil }
        return Page(type: head.type, policy: head.policy, savedAhead: head.savedAhead, body: Data(all[(end + 1)...]))
    }

    /// An uploaded file, if it is here. Its date says when it was last played, to the hour.
    func media(_ name: String) -> URL? {
        guard isMediaName(name) else { return nil }
        let at = media.appendingPathComponent(name)
        guard let used = (try? files.attributesOfItem(atPath: at.path))?[.modificationDate] as? Date else { return nil }
        if abs(used.timeIntervalSinceNow) > 3600 { try? files.setAttributes([.modificationDate: Date()], ofItemAtPath: at.path) }
        return at
    }

    /// Fetch the files `wanted` that are not here, in playing order, making room for them. One that fails is tried next time.
    func fetch(from address: Address, _ wanted: [String]) async throws {
        for old in (try? files.contentsOfDirectory(at: media, includingPropertiesForKeys: nil)) ?? [] where old.pathExtension == "part" {
            try? files.removeItem(at: old)
        }
        let needed = Set(wanted)
        for name in wanted {
            try Task.checkCancellation()
            let to = media.appendingPathComponent(name)
            guard !files.fileExists(atPath: to.path), let url = address.url(mediaPath + name) else { continue }
            _ = try await Http.download(url, into: to) { [weak self] size in self?.makeRoom(size, wanted: needed) ?? false }
        }
    }

    private func makeRoom(_ size: Int64, wanted: Set<String>) -> Bool {
        let all = (try? files.contentsOfDirectory(at: media, includingPropertiesForKeys: nil)) ?? []
        let kept: [Kept] = all.filter { isMediaName($0.lastPathComponent) }.compactMap { at in
            guard let about = try? files.attributesOfItem(atPath: at.path), let size = about[.size] as? NSNumber,
                  let used = about[.modificationDate] as? Date else { return nil }
            return Kept(name: at.lastPathComponent, size: size.int64Value, used: used)
        }
        let free = ((try? files.attributesOfFileSystem(forPath: media.path))?[.systemFreeSize] as? NSNumber)?.int64Value ?? 0
        guard let out = toDelete(kept, wanted: wanted, need: size, free: free, keepFree: Self.keepFree, cap: Self.cap) else { return false }
        for name in out { try? files.removeItem(at: media.appendingPathComponent(name)) }
        return true
    }

    /// Forget everything: the device goes to another Relay.
    func clear() {
        lock.withLock {
            for folder in [media, pages] {
                for file in (try? files.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? [] { try? files.removeItem(at: file) }
            }
        }
    }
}

/// Keeps what Relay says as it passes, and says it again while Relay is away.
final class Keeper: @unchecked Sendable {
    static let state = "/signage/_/state/"
    let cache: Cache
    private let lock = NSLock()
    /// A page asks for several things in a row. When Relay misses one, the rest are not waited for as well.
    private var awayUntil = ContinuousClock.now

    init(_ cache: Cache) { self.cache = cache }

    /// From Relay, kept as it passes; what was kept when Relay does not answer.
    func through(_ address: Address, _ target: String) async -> Cache.Page? {
        let path = String(target.prefix { $0 != "?" })
        if lock.withLock({ .now < awayUntil }), let page = kept(path) { return page }
        guard let url = address.url(target) else { return kept(path) }
        do {
            let fresh = try await Http.get(url)
            guard fresh.status == 200 else { return kept(path) }
            keep(path, fresh)
            return Cache.Page(type: fresh.type, policy: fresh.policy, savedAhead: nil, body: fresh.body)
        } catch {
            lock.withLock { awayUntil = .now + .seconds(10) }
            return kept(path)
        }
    }

    func kept(_ path: String) -> Cache.Page? {
        guard var page = cache.load(path) else { return nil }
        if let ahead = page.savedAhead { page.body = stateNow(page.body, ahead: ahead, now: millis()) }
        return page
    }

    /// Written only when it changed: this is asked for all day, and storage wears out.
    func keep(_ path: String, _ reply: Reply) {
        let before = cache.load(path)
        let ahead = path.hasPrefix(Self.state) ? clockAhead(reply.body, now: millis()) : nil
        if let before {
            let same = path.hasPrefix(Self.state) ? sameState(before.body, ahead: before.savedAhead, reply.body, ahead: ahead)
                : before.policy == reply.policy && before.body == reply.body
            if same { return }
        }
        cache.save(path, Cache.Page(type: reply.type, policy: reply.policy, savedAhead: ahead, body: reply.body))
    }

    /// Fetch what the screen plays, so it is all here before Relay goes away. True when Relay has a newer page than the one
    /// kept, which is only looked at when `page` is asked for.
    func sync(_ address: Address, _ path: String, page: Bool) async throws -> Bool {
        let statePath = Self.state + path.split(separator: "/").last.map(String.init)!
        guard let stateUrl = address.url(statePath), let pageUrl = address.url(path) else { return false }
        let state = try await Http.get(stateUrl)
        guard state.status == 200 else { return false }
        keep(statePath, state)
        var newer = false
        if page, let before = cache.load(path)?.body {
            let fresh = try await Http.get(pageUrl)
            if fresh.status == 200, fresh.body != before {
                keep(path, fresh)
                newer = true
            }
        }
        try await cache.fetch(from: address, mediaIn(state.body))
        return newer
    }
}
