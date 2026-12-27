import SwiftUI
import UIKit

/// Shows a screen: a web view on iPhone and iPad, drawn natively on Apple TV.
@MainActor
protocol Player: AnyObject {
    var view: UIView { get }
    /// Told true when the screen cannot be opened, false when it is.
    var failed: (Bool) -> Void { get set }
    /// Whether a touch is for what is shown, a board with buttons.
    var takesInput: Bool { get }
    func show(_ address: Address, _ path: String)
    func showDemo()
    func sync()
    func stop()
    func pause()
    func resume()
}

/// The whole app: choose a Relay, show a code until someone adds the device there, then play the screen it is given.
@MainActor
final class Model: ObservableObject {
    /// What is over the player.
    enum Card: Equatable {
        case find
        case address
        case status(Status)
        case menu
        case pin
        case newPin
    }

    struct Status: Equatable {
        var title: LocalizedStringResource
        var note: LocalizedStringResource
        var code: String?
        var isPlayerFailed = false
    }

    private static let waiting: Duration = .seconds(3)
    private static let playing: Duration = .seconds(10)
    /// Hellos missed in a row before looking for Relay at another address.
    private static let lookAfter = 3
    private static let pinTries = 5

    @Published private(set) var card: Card?
    @Published private(set) var relays: [RelayServer] = []
    @Published private(set) var hint = false
    @Published private(set) var problem: LocalizedStringResource?
    @Published private(set) var hasPin = false
    @Published private(set) var isDemo = false
    /// Set while this device is a live display and not a signage screen.
    @Published private(set) var live: Live?

    let player: Player
    private let keeper: Keeper
    private let settings = Settings()
    private let cache = Cache(root: Cache.place)
    private var finder: Finder?
    private var hellos: Task<Void, Never>?
    private var hinting: Task<Void, Never>?
    private var misses = 0
    private var active = false
    private var wrong = 0
    private var waitUntil = ContinuousClock.now

    init() {
        keeper = Keeper(cache)
        player = Self.player(keeper)
        hasPin = settings.pin != nil
        player.failed = { [weak self] in self?.playerFailed($0) }
        begin()
    }

    private static func player(_ keeper: Keeper) -> Player {
        #if os(tvOS)
        TvPlayer(keeper)
        #else
        WebPlayer(keeper)
        #endif
    }

    /// The app is on screen, or is not.
    func set(active now: Bool) {
        guard now != active else { return }
        active = now
        UIApplication.shared.isIdleTimerDisabled = now
        if now {
            player.resume()
            live?.start()
            hello()
            if card == .find { look() }
        } else {
            hellos?.cancel()
            finder?.stop()
            finder = nil
            player.pause()
            live?.stop()
        }
    }

    /// Where the app is at a start: at its screen at once, with or without Relay, or at the first thing still to do.
    private func begin() {
        guard let relay = settings.relay else { return find() }
        if settings.isLive { return showLive(relay) }
        guard let path = settings.path else {
            card = .status(Status(title: "Connecting", note: "Asking \(relay.name) which screen to show."))
            return
        }
        card = nil
        player.show(relay.address, path)
    }

    // MARK: - a live display

    func startLive() {
        hellos?.cancel()
        settings.isLive = true
        settings.path = nil
        begin()
    }

    func endLive() {
        dropLive()
        settings.isLive = false
        begin()
        hello()
    }

    private func dropLive() {
        live?.stop()
        live = nil
    }

    private func showLive(_ relay: RelayServer) {
        card = nil
        player.stop()
        if live?.relay.address == relay.address { return }
        dropLive()
        let fresh = Live(relay, settings, makePlayer: { [keeper] in Self.player(keeper) }, askViewer: { [weak self] in await self?.askViewer(relay) },
                         missing: { [weak self] in self?.lookForMoved(relay) })
        live = fresh
        if active { fresh.start() }
    }

    /// Where Relay serves its caption pages, asked of its signage.
    private func askViewer(_ relay: RelayServer) async -> Int? {
        guard let url = relay.address.url("/signage/_/device"), let reply = try? await Http.post(url, about), reply.status == 200 else { return nil }
        return Json(data: reply.body)["viewer_port"].number.map { Int($0) }
    }

    // MARK: - choosing a Relay

    func find() {
        player.stop()
        relays = []
        problem = nil
        card = .find
        if active { look() }
    }

    private func look() {
        finder?.stop()
        finder = Finder { [weak self] found in
            if self?.card == .find { self?.relays = found }
        }
        finder?.start()
    }

    func typeAddress() {
        problem = nil
        card = .address
    }

    func enter(address typed: String) {
        guard let address = readAddress(typed) else {
            problem = "That is not an address. Try something like 192.168.1.20."
            return
        }
        connect(RelayServer(name: address.host, address: address, id: ""))
    }

    func connect(_ relay: RelayServer) {
        finder?.stop()
        finder = nil
        misses = 0
        settings.relay = relay
        begin()
        hello()
    }

    func startDemo() {
        isDemo = true
        finder?.stop()
        finder = nil
        card = nil
        player.showDemo()
        showHint()
    }

    func leaveRelay() {
        isDemo = false
        dropLive()
        hellos?.cancel()
        settings.relay = nil
        player.stop()
        cache.clear()
        find()
    }

    // MARK: - Relay

    /// Ask Relay what this device shows, now and every few seconds.
    private func hello() {
        hellos?.cancel()
        guard active, !isDemo, !settings.isLive, let relay = settings.relay, let url = relay.address.url("/signage/_/device") else { return }
        let about = about
        hellos = Task {
            while !Task.isCancelled {
                let reply = try? await Http.post(url, about)
                if Task.isCancelled { return }
                answered(relay, reply.map { readHello(status: $0.status, body: $0.body) } ?? .unreachable)
                if Task.isCancelled { return }
                try? await Task.sleep(for: settings.path == nil ? Self.waiting : Self.playing)
            }
        }
    }

    private var about: [String: String] {
        ["key": settings.key, "name": UIDevice.current.name, "model": Self.model,
         "platform": "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)", "version": Self.version]
    }

    private func answered(_ relay: RelayServer, _ said: Hello) {
        misses = said == .unreachable ? misses + 1 : 0
        if misses == 0 {
            if card != .find {
                finder?.stop()
                finder = nil
            }
        } else if misses >= Self.lookAfter {
            lookForMoved(relay)
        }
        switch said {
        case .waiting(let code):
            // Relay does not know this device, or forgot it: whatever it showed is no longer its to show.
            forgetScreen()
            say(Status(title: "Add this screen in Relay", note: "On Relay's Signage page, under Screens, enter this code and choose what this device shows.", code: code))
        case .paired(let name, nil):
            forgetScreen()
            say(Status(title: "Ready for a screen", note: "On Relay's Signage page, under Screens, choose what “\(name)” shows."))
        case .paired(_, let path?):
            let first = settings.path == nil
            settings.path = path
            if !menuOpen, !isPlayerFailed { card = nil }
            player.show(relay.address, path)
            player.sync()
            if first { showHint() }
        // A screen that has something to play plays it, whatever is wrong with Relay.
        case .unreachable where settings.path == nil:
            say(away(relay))
        case .noSignage where settings.path == nil:
            say(Status(title: "Signage does not answer", note: "Relay was found at \(relay.name), but not its signage for this app. Switch Signage on in Relay, or update Relay. This device keeps trying."))
        case .wrongName where settings.path == nil:
            say(Status(title: "Signage does not answer", note: "Relay does not answer to the name \(relay.address.host). Choose another Relay and type the IP address of its computer instead."))
        case .busy where settings.path == nil:
            say(Status(title: "Connecting", note: "\(relay.name) cannot add devices right now. This device keeps trying."))
        default:
            break
        }
    }

    private func away(_ relay: RelayServer) -> Status {
        Status(title: "Relay is offline or this device is not connected", note: "\(relay.name) does not answer. This device keeps trying. Check that Relay is running and that both are on the same network.")
    }

    private func say(_ status: Status) {
        if !menuOpen { card = .status(status) }
    }

    private func forgetScreen() {
        guard settings.path != nil else { return }
        settings.path = nil
        player.stop()
    }

    /// Relay's computer may have been given another address: look for the same install elsewhere.
    private func lookForMoved(_ relay: RelayServer) {
        guard !relay.id.isEmpty, finder == nil else { return }
        finder = Finder { [weak self] found in
            guard let self, settings.relay?.id == relay.id, let moved = found.first(where: { $0.id == relay.id && $0.address != relay.address }) else { return }
            finder?.stop()
            finder = nil
            misses = 0
            settings.moved(to: moved)
            if !menuOpen { begin() }
            hello()
        }
        finder?.start()
    }

    private var isPlayerFailed: Bool {
        if case .status(let status) = card { return status.isPlayerFailed }
        return false
    }

    private func playerFailed(_ failing: Bool) {
        if menuOpen || isDemo { return }
        if !failing {
            if isPlayerFailed { card = nil }
        } else if let relay = settings.relay, card == nil {
            var status = away(relay)
            status.isPlayerFailed = true
            card = .status(status)
        }
    }

    // MARK: - the menu

    private var menuOpen: Bool { card == .menu || card == .pin || card == .newPin }
    var relayName: String { settings.relay?.name ?? "" }

    func showHint() {
        hinting?.cancel()
        hint = true
        hinting = Task {
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { hint = false }
        }
    }

    func openMenu() {
        guard !menuOpen else { return }
        // Whoever may not change a live display may not leave it either.
        if let live, live.isLocked {
            live.isChoosing = true
            return
        }
        problem = nil
        hint = false
        card = settings.pin == nil ? .menu : .pin
    }

    func closeMenu() {
        problem = nil
        card = nil
        if isDemo { return }
        // Whatever Relay said while the menu was up is asked again.
        begin()
        hello()
    }

    func backToMenu() {
        problem = nil
        card = .menu
    }

    func choosePin() {
        problem = nil
        card = .newPin
    }

    func removePin() {
        settings.pin = nil
        hasPin = false
    }

    func enter(newPin typed: String) {
        guard isPin(typed) else {
            problem = "Use 4 to 8 digits."
            return
        }
        settings.pin = typed
        hasPin = true
        backToMenu()
    }

    func enter(pin typed: String) {
        if .now < waitUntil {
            problem = "Too many tries. Wait half a minute."
        } else if typed == settings.pin {
            wrong = 0
            backToMenu()
        } else {
            wrong += 1
            if wrong % Self.pinTries == 0 { waitUntil = .now + .seconds(30) }
            problem = "That is not the PIN."
        }
    }

    // MARK: - this device

    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""

    /// Such as "iPad14,3"; the system gives apps no other name for the model.
    private static let model: String = {
        if let simulated = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return simulated }
        var about = utsname()
        uname(&about)
        return withUnsafeBytes(of: &about.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    }()
}
