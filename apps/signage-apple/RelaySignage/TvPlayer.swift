#if os(tvOS)
import AVFoundation
import ImageIO
import UIKit

/// Plays a screen on Apple TV, which has no web view: the pictures, videos, countdowns, alerts and pushed files of Relay's own
/// player script (`app/modules/signage/static/player.js`), drawn natively. Web pages, YouTube, boards and live views are skipped.
@MainActor
final class TvPlayer: Player {
    private static let fade: TimeInterval = 0.8
    private static let quiet: TimeInterval = 45      // Relay says something on a screen's stream at least every 15 seconds
    private static let retryMax: Double = 60

    private enum Source: Equatable {
        case screen(Address, path: String)
        case demo
    }

    let stage = StageView()
    var view: UIView { stage }
    var failed: (Bool) -> Void = { _ in }
    var takesInput: Bool { false }

    private let keeper: Keeper
    private var showing: Source?
    private var following: Task<Void, Never>?
    private var reporting: Task<Void, Never>?
    private var syncing: Task<Void, Never>?
    private var syncedAt = ContinuousClock.now - .seconds(3600)

    private var reel = Reel()
    /// Relay's clock minus this device's.
    private var ahead: Int64 = 0
    private var index = -1
    /// The item on screen, or the one loading to take its place.
    private var item: Item?
    private var current: (item: Item, view: UIView)?
    private var failures = 0
    private var loading: Task<Void, Never>?
    private var timer: Task<Void, Never>?
    private var watching: Task<Void, Never>?
    private var heard = false

    private var taken: Takeover?
    private var takenTimer: Task<Void, Never>?
    private var ended: [String] = []
    private var refused: (takeover: Takeover, wait: Double, timer: Task<Void, Never>)?

    init(_ keeper: Keeper) { self.keeper = keeper }

    private var now: Int64 { millis() + ahead }

    // MARK: - following a screen

    func show(_ address: Address, _ path: String) { open(.screen(address, path: path)) }

    func showDemo() { open(.demo) }

    private func open(_ source: Source) {
        if source == showing, following != nil { return }
        stop()
        showing = source
        resume()
        sync()
    }

    func stop() {
        pause()
        showing = nil
        syncing?.cancel()
        syncing = nil
        syncedAt = .now - .seconds(3600)
        forgetRefused()
        ended = []
        load(Reel())
    }

    func pause() {
        for task in [following, reporting, timer, watching, loading] { task?.cancel() }
        following = nil
        (current?.view as? VideoView)?.player.pause()
        (stage.over.subviews.first as? VideoView)?.player.pause()
    }

    func resume() {
        guard let showing, following == nil else { return }
        // Back from the background: whatever was up plays on from there.
        if let taken, let video = stage.over.subviews.first as? VideoView {
            start(video, taken: taken)
        } else if let current, current.item == item {
            schedule(current.item, current.view)
        } else if item != nil {
            index -= 1      // it was still loading: begin it again
            next()
        }
        switch showing {
        case .demo:
            following = Task {}
            load(Self.demo())
        case .screen(let address, let path):
            let slug = path.split(separator: "/").last.map(String.init) ?? ""
            following = Task { await follow(address, slug) }
            reporting = Task {
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(30))
                    if !Task.isCancelled { report() }
                }
            }
        }
    }

    /// What was kept at once, then every change Relay pushes. A stream that ends or goes quiet is opened again.
    private func follow(_ address: Address, _ slug: String) async {
        let path = Keeper.state + slug
        if current == nil, let kept = keeper.kept(path) { take(kept.body) }
        while !Task.isCancelled {
            do {
                guard let url = address.url("/signage/_/events/" + slug) else { return }
                var request = URLRequest(url: url)
                request.timeoutInterval = Self.quiet
                let (bytes, response) = try await Http.session.bytes(for: request)
                defer { bytes.task.cancel() }
                if (response as? HTTPURLResponse)?.statusCode == 200 {
                    // Relay writes each message on one line. A ping has an `event` line of its own before its data.
                    var isPing = false
                    for try await line in bytes.lines {
                        if !heard {
                            heard = true
                            report()
                        }
                        if line.hasPrefix("event:") {
                            isPing = true
                        } else if line.hasPrefix("data:") {
                            let body = Data(line.dropFirst(5).trimmingCharacters(in: .whitespaces).utf8)
                            if !isPing {
                                take(body)
                                keeper.keep(path, Reply(status: 200, type: "application/json", policy: nil, body: body))
                                syncedAt = .now - .seconds(3600)
                                sync()
                            }
                            isPing = false
                        }
                    }
                }
            } catch {
                // Relay is away: what is here plays on.
            }
            heard = false
            try? await Task.sleep(for: .seconds(5))
        }
    }

    func sync() {
        guard case .screen(let address, let path) = showing, syncing == nil, .now - syncedAt >= .seconds(60) else { return }
        syncedAt = .now
        syncing = Task {
            _ = try? await keeper.sync(address, path, page: false)
            if !Task.isCancelled { syncing = nil }
        }
    }

    private func post(_ what: String, _ json: [String: Any]) {
        guard case .screen(let address, let path) = showing, let slug = path.split(separator: "/").last,
              let url = address.url("/signage/_/\(what)/\(slug)") else { return }
        Task { _ = try? await Http.post(url, json) }
    }

    /// A screen that has stopped hearing from Relay is not online, so it does not say it is.
    private func report() {
        guard heard else { return }
        let on = current?.item
        var label = on?.label ?? ""
        if let refused { label = "Could not load the pushed file \(refused.takeover.item?.label ?? "")" + (label.isEmpty ? "" : "; showing \(label)") }
        if on == nil, reel.onlyWeb { label = "Apple TV cannot show web pages" }
        post("now", ["item": refused == nil ? (on?.number as Any? ?? NSNull()) : NSNull(), "label": label])
    }

    // MARK: - the playlist

    private func take(_ state: Data) {
        if let reel = Reel(state) { load(reel) }
    }

    private func load(_ fresh: Reel) {
        reel = fresh
        if let time = fresh.serverTime { ahead = time - millis() }
        stage.turn = fresh.turn
        stage.banner = fresh.banner
        stage.note = fresh.onlyWeb ? String(localized: "This screen shows web pages, which Apple TV cannot. Give it a playlist of pictures and videos in Relay.") : nil
        takeOver(fresh.takeover)
        guard let item, let at = fresh.items.firstIndex(where: { $0.id == item.id }) else { return next() }
        index = at
        // A new state that still has the item carries on. One that changed under the same id is shown anew.
        if fresh.items[at] != item {
            if case .countdown = item.kind, let view = current?.view as? CountdownView, current?.item.id == item.id {
                self.item = fresh.items[at]
                current?.item = fresh.items[at]
                view.item = fresh.items[at]
            } else {
                index = at - 1
                return next()
            }
        }
        // The only item has no timer, so one joining it (or the last other one leaving) sets the clock again.
        if let current, current.item.id == item.id, (reel.playable(at: now).count == 1) != wasOnly { schedule(current.item, current.view) }
    }

    private var wasOnly = false

    private func after(_ seconds: Double, _ work: @escaping @MainActor () -> Void) -> Task<Void, Never> {
        Task {
            try? await Task.sleep(for: .seconds(max(0, seconds)))
            if !Task.isCancelled { work() }
        }
    }

    private func next() {
        timer?.cancel()
        watching?.cancel()
        loading?.cancel()
        guard let at = reel.next(after: index, at: now) else {
            stage.clear()
            current = nil
            item = nil
            index = -1
            report()
            return
        }
        index = at
        let coming = reel.items[at]
        item = coming
        loading = Task { [self] in
            let view = await element(coming)
            guard !Task.isCancelled else { return }
            guard let view else {
                failures += 1
                // Every item failing (Relay away and nothing kept): wait before trying again, never spin.
                timer = after(failures >= max(1, reel.playable(at: now).count) ? 5 : 0.5) { [weak self] in self?.next() }
                return
            }
            failures = 0
            stage.bring(view, fade: coming.fades && current != nil ? Self.fade : 0)
            current = (coming, view)
            report()
            schedule(coming, view)
        }
    }

    private func schedule(_ item: Item, _ view: UIView) {
        timer?.cancel()
        watching?.cancel()
        if taken != nil { return }      // a takeover is up: the playlist waits, and carries on when it ends
        let only = reel.playable(at: now).count == 1
        wasOnly = only
        if let video = view as? VideoView {
            video.loops = only && item.seconds <= 0
            video.onEnd = { [weak self] in if !only { self?.next() } else { video.again() } }
            video.play()
            if item.seconds > 0 { timer = after(item.seconds) { [weak self] in self?.next() } }
            watching = watch(video) { [weak self] in self?.next() }
            return
        }
        if let countdown = view as? CountdownView { countdown.onEnd = { [weak self] in if self?.taken == nil { self?.next() } } }
        if only { return }      // one picture: just leave it up
        timer = after(item.seconds > 0 ? item.seconds : 10) { [weak self] in self?.next() }
    }

    /// Move on from a video that fails or stops moving part way: its last frame would otherwise stay up.
    private func watch(_ video: VideoView, _ broken: @escaping @MainActor () -> Void) -> Task<Void, Never> {
        Task {
            var at = video.position
            var still = 0
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                if Task.isCancelled { return }
                still = video.position == at ? still + 1 : 0
                at = video.position
                if still >= 3 || video.isBroken { return broken() }
            }
        }
    }

    // MARK: - what is shown

    private func element(_ item: Item) async -> UIView? {
        switch item.kind {
        case .image:
            guard let picture = await picture(item.url) else { return nil }
            let out = UIImageView(image: picture)
            out.contentMode = item.fills ? .scaleAspectFill : .scaleAspectFit
            out.clipsToBounds = true
            return out
        case .video:
            guard let url = address(item.url) else { return nil }
            let out = VideoView(url, fills: item.fills, sound: reel.sound)
            return await out.isReady() ? out : nil
        case .countdown:
            return CountdownView(item) { [weak self] in self?.now ?? millis() }
        case .other:
            return nil
        }
    }

    /// Where a file is: on this device when it is kept, otherwise at Relay.
    private func address(_ url: String) -> URL? {
        if showing == .demo { return Bundle.main.url(forResource: url, withExtension: nil) }
        if url.hasPrefix(mediaPath), let kept = keeper.cache.media(String(url.dropFirst(mediaPath.count))) { return kept }
        guard case .screen(let address, _) = showing, url.hasPrefix("/") else { return URL(string: url) }
        return address.url(url)
    }

    private func picture(_ url: String) async -> UIImage? {
        guard let at = address(url) else { return nil }
        return await Task.detached(priority: .userInitiated) {
            let data = at.isFileURL ? try? Data(contentsOf: at, options: .mappedIfSafe) : try? await Http.picture(at)
            // Never larger than a 4K screen: a photo from a camera would take hundreds of megabytes.
            let options = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                           kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: 3840] as CFDictionary
            guard let data, let source = CGImageSourceCreateWithData(data as CFData, nil),
                  let picture = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else { return nil }
            return UIImage(cgImage: picture)
        }.value
    }

    // MARK: - takeovers

    private func takeOver(_ asked: Takeover?) {
        if let refused, refused.takeover.id != asked?.id { forgetRefused() }
        // A live view is a web page: the playlist plays on.
        guard let asked, let item = asked.item, item.kind != .other else { return endTakeover(remember: false) }
        if taken?.id == asked.id || refused != nil || ended.contains(asked.id) { return }
        endTakeover(remember: false)
        startTakeover(asked, item)
    }

    private func forgetRefused() {
        refused?.timer.cancel()
        refused = nil
    }

    private func startTakeover(_ asked: Takeover, _ item: Item) {
        taken = asked
        timer?.cancel()
        watching?.cancel()
        (current?.view as? VideoView)?.player.pause()
        takenTimer = Task { [self] in
            let view = await element(item)
            guard !Task.isCancelled, taken?.id == asked.id else { return }
            guard let view else { return takeoverFailed(asked, item) }
            forgetRefused()
            stage.cover(view)
            if let video = view as? VideoView {
                start(video, taken: asked)
            } else if asked.once {
                takenTimer = after(asked.seconds > 0 ? asked.seconds : 10) { [weak self] in self?.finish(asked, played: true) }
            }
            if !asked.once, let until = asked.until {
                takenTimer = after(Double(until - now) / 1000) { [weak self] in self?.finish(asked, played: false) }
            }
        }
    }

    private func start(_ video: VideoView, taken asked: Takeover) {
        video.loops = !asked.once
        video.onEnd = { [weak self] in if asked.once { self?.finish(asked, played: true) } else { video.again() } }
        video.play()
        watching = watch(video) { [weak self] in if let item = asked.item { self?.takeoverFailed(asked, item) } }
    }

    private func finish(_ asked: Takeover, played: Bool) {
        guard taken?.id == asked.id else { return }
        if played, asked.once, let number = asked.number { post("done", ["id": number]) }
        endTakeover(remember: true)
    }

    /// A pushed file would not load: the playlist carries on, Relay is told, and it is tried again, less often each time.
    private func takeoverFailed(_ asked: Takeover, _ item: Item) {
        let wait = refused.map { min($0.wait * 2, Self.retryMax) } ?? 5
        forgetRefused()
        refused = (asked, wait, after(wait) { [weak self] in
            guard let self else { return }
            if let until = asked.until, until <= now { return forgetRefused() }
            startTakeover(asked, item)
        })
        endTakeover(remember: false)
        report()
    }

    private func endTakeover(remember: Bool) {
        guard let was = taken else { return }
        taken = nil
        takenTimer?.cancel()
        watching?.cancel()
        if remember {
            ended.append(was.id)
            if ended.count > 50 { ended.removeFirst() }
        }
        stage.uncover()
        // The playlist picks up where it was.
        if let current { schedule(current.item, current.view) } else { next() }
    }

    private static func demo() -> Reel {
        let state: [String: Any] = [
            "items": [
                ["id": 1, "type": "image", "url": "welcome.png", "duration_s": 8, "transition": "fade"],
                ["id": 2, "type": "image", "url": "events.png", "duration_s": 8, "transition": "fade"],
                ["id": 3, "type": "countdown", "heading": "Service starts in", "zero_text": "Welcome", "duration_s": 8, "transition": "fade",
                 "target_ms": millis() + 15 * 60_000],
            ],
            "utc_offset_min": 0, "server_time": millis(),
        ]
        return (try? JSONSerialization.data(withJSONObject: state)).flatMap(Reel.init) ?? Reel()
    }
}

/// The whole picture, turned for a TV mounted on its side: two layers for the playlist, one over them for what takes the
/// screen, and the alert banner on top.
final class StageView: UIView {
    let over = UIView()
    private let turned = UIView()
    private let playlist = UIView()
    private let bar = PaddedLabel()
    private let words = UILabel()

    var turn = 0 { didSet { if turn != oldValue { setNeedsLayout() } } }
    var banner: String? {
        didSet {
            bar.text = banner
            bar.isHidden = banner == nil
            if banner != oldValue { setNeedsLayout() }
        }
    }
    var note: String? {
        didSet {
            words.text = note
            words.isHidden = note == nil
        }
    }

    init() {
        super.init(frame: .zero)
        backgroundColor = .black
        clipsToBounds = true
        addSubview(turned)
        words.textColor = .white
        words.numberOfLines = 0
        words.textAlignment = .center
        words.font = .systemFont(ofSize: 38)
        words.isHidden = true
        over.backgroundColor = .black
        over.isHidden = true
        bar.backgroundColor = UIColor(red: 0xC6 / 255, green: 0x28 / 255, blue: 0x28 / 255, alpha: 1)
        bar.textColor = .white
        bar.numberOfLines = 0
        bar.textAlignment = .center
        bar.isHidden = true
        for part in [words, playlist, over, bar] { turned.addSubview(part) }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        let side = turn == 90 || turn == 270
        let size = side ? CGSize(width: bounds.height, height: bounds.width) : bounds.size
        turned.transform = .identity
        turned.bounds = CGRect(origin: .zero, size: size)
        turned.center = CGPoint(x: bounds.midX, y: bounds.midY)
        turned.transform = CGAffineTransform(rotationAngle: CGFloat(turn) * .pi / 180)
        for part in [playlist, over] {
            part.frame = turned.bounds
            part.subviews.forEach { $0.frame = turned.bounds }
        }
        words.frame = turned.bounds.insetBy(dx: size.width * 0.15, dy: size.height * 0.1)
        bar.font = .systemFont(ofSize: size.height * (side ? 0.04 : 0.06), weight: .bold)
        bar.inset = UIEdgeInsets(top: size.height * 0.022, left: size.width * 0.03, bottom: size.height * 0.022, right: size.width * 0.03)
        let tall = bar.sizeThatFits(size).height
        bar.frame = CGRect(x: 0, y: size.height - tall, width: size.width, height: tall)
    }

    private func put(_ view: UIView, in part: UIView) {
        view.frame = turned.bounds
        view.backgroundColor = .black
        part.addSubview(view)
    }

    func bring(_ view: UIView, fade: TimeInterval) {
        let old = playlist.subviews
        put(view, in: playlist)
        guard fade > 0 else { return old.forEach { $0.removeFromSuperview() } }
        view.alpha = 0
        UIView.animate(withDuration: fade) { view.alpha = 1 } completion: { _ in old.forEach { $0.removeFromSuperview() } }
    }

    func clear() { playlist.subviews.forEach { $0.removeFromSuperview() } }

    func cover(_ view: UIView) {
        uncover()
        put(view, in: over)
        over.isHidden = false
    }

    func uncover() {
        over.subviews.forEach { $0.removeFromSuperview() }
        over.isHidden = true
    }
}

private final class PaddedLabel: UILabel {
    var inset = UIEdgeInsets.zero

    override func drawText(in rect: CGRect) { super.drawText(in: rect.inset(by: inset)) }

    override func sizeThatFits(_ size: CGSize) -> CGSize {
        let text = super.sizeThatFits(CGSize(width: size.width - inset.left - inset.right, height: size.height))
        return CGSize(width: size.width, height: text.height + inset.top + inset.bottom)
    }
}

final class VideoView: UIView {
    let player: AVPlayer
    var onEnd: () -> Void = {}
    var loops = false
    private let playing: AVPlayerItem
    private var ending: NSObjectProtocol?

    override static var layerClass: AnyClass { AVPlayerLayer.self }

    init(_ url: URL, fills: Bool, sound: Bool) {
        playing = AVPlayerItem(url: url)
        player = AVPlayer(playerItem: playing)
        super.init(frame: .zero)
        player.isMuted = !sound
        player.actionAtItemEnd = .pause
        player.preventsDisplaySleepDuringVideoPlayback = true
        (layer as? AVPlayerLayer)?.player = player
        (layer as? AVPlayerLayer)?.videoGravity = fills ? .resizeAspectFill : .resizeAspect
        ending = NotificationCenter.default.addObserver(forName: AVPlayerItem.didPlayToEndTimeNotification, object: playing, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                if self.loops { self.again() } else { self.onEnd() }
            }
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    deinit { if let ending { NotificationCenter.default.removeObserver(ending) } }

    /// Whether it can play; looked at until it says so, for as long as a slow network may take.
    func isReady() async -> Bool {
        for _ in 0..<200 {
            switch playing.status {
            case .readyToPlay: return true
            case .failed: return false
            default: try? await Task.sleep(for: .milliseconds(100))
            }
            if Task.isCancelled { return false }
        }
        return false
    }

    var position: Double { player.currentTime().seconds }
    var isBroken: Bool { playing.status == .failed }

    func play() { player.play() }

    func again() {
        player.seek(to: .zero)
        player.play()
    }

    override func didMoveToSuperview() {
        super.didMoveToSuperview()
        if superview == nil { player.pause() }
    }
}

/// "Service starts in 04:59", counted by Relay's clock so a wrong clock on the TV does not shift it.
final class CountdownView: UIView {
    var item: Item { didSet { draw() } }
    var onEnd: () -> Void = {}
    private let now: () -> Int64
    private let head = UILabel()
    private let clock = UILabel()
    private var tick: Timer?

    init(_ item: Item, now: @escaping () -> Int64) {
        self.item = item
        self.now = now
        super.init(frame: .zero)
        for label in [head, clock] {
            label.textColor = .white
            label.textAlignment = .center
            label.adjustsFontSizeToFitWidth = true
            label.minimumScaleFactor = 0.3
            addSubview(label)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        tick?.invalidate()
        tick = nil
        guard window != nil else { return }
        tick = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.draw() }
        }
        draw()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        draw()
    }

    private func draw() {
        guard case .countdown(let heading, let zero, let target) = item.kind else { return }
        let left = target - now()
        let over = left <= 0
        head.text = over ? "" : heading
        clock.text = over && !zero.isEmpty ? zero : clockText(left)
        let w = bounds.width, h = bounds.height
        head.font = .systemFont(ofSize: min(w * 0.06, h * 0.09))
        let size = over && !zero.isEmpty ? min(w * 0.08, h * 0.12) : min(w * (left >= 86_400_000 ? 0.09 : 0.18), h * 0.3)
        clock.font = .monospacedDigitSystemFont(ofSize: size, weight: .bold)
        let headTall = head.text?.isEmpty == false ? head.font.lineHeight : 0
        let top = (h - headTall - clock.font.lineHeight) / 2
        let wide = w * 0.92
        head.frame = CGRect(x: w * 0.04, y: top, width: wide, height: headTall)
        clock.frame = CGRect(x: w * 0.04, y: top + headTall, width: wide, height: clock.font.lineHeight)
        if over, zero.isEmpty { onEnd() }
    }
}
#endif
