import SwiftUI
import UIKit

extension Tone {
    /// As words on a dark ground.
    var ink: Color {
        switch self {
        case .plain: .words
        case .quiet: .quiet
        case .good: .main
        case .warn: Color(hex: 0xF5B342)
        case .bad: Color(hex: 0xF87171)
        case .info: Color(hex: 0x93C5FD)
        }
    }

    /// As a ground under white words.
    var flood: Color {
        switch self {
        case .good: Color(hex: 0x15803D)
        case .bad: Color(hex: 0xC81E1E)
        case .warn: Color(hex: 0x92400E)
        case .quiet, .info: Color(hex: 0x3F3F46)
        case .plain: .ground
        }
    }
}

#if os(tvOS)
private let least = (width: 560.0, height: 380.0)
private let basis = 30.0
private let gap = 24.0
#else
private let least = (width: 300.0, height: 220.0)
private let basis = 17.0
private let gap = 8.0
#endif

/// Everything a live display shows: its feeds, what is chosen, and what Relay has to say over them.
struct LiveView: View {
    @ObservedObject var live: Live
    let openMenu: () -> Void
    /// The one feed that has the whole screen.
    @State private var only: String?
    @State private var barUntil = 0.0
    @State private var hasBar = true
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    var body: some View {
        ZStack(alignment: .top) {
            Color.black.ignoresSafeArea()
            if live.isChoosing {
                FeedPicker(live: live, openMenu: openMenu)
            } else {
                tiles
                #if os(iOS)
                if hasBar || voiceOver { bar }
                #endif
            }
            NoticesView(live: live)
        }
        #if os(iOS)
        // Not for a tap on a button: the bar would cover the buttons at the bottom just when someone is pressing them.
        .contentShape(.rect)
        .onTapGesture { showBar() }
        #endif
        .onAppear { showBar() }
        #if os(tvOS)
        .onExitCommand(perform: back)
        .onPlayPauseCommand { live.isChoosing = true }
        #endif
        .task(id: barUntil) {
            try? await Task.sleep(for: .seconds(max(0, barUntil - clockNow)))
            if !Task.isCancelled { withAnimation { hasBar = false } }
        }
    }

    private func showBar() {
        live.touched()
        withAnimation { hasBar = true }
        barUntil = clockNow + 6
    }

    private func back() {
        live.touched()
        if let alert = live.notices.last(where: { !$0.banner }) {
            live.close(alert)
        } else if live.isChoosing, !live.feeds.isEmpty {
            live.isChoosing = false
        } else if live.isChoosing {
            openMenu()
        } else if only != nil {
            only = nil
        } else {
            live.isChoosing = true
        }
    }

    private var shown: [Feed] {
        let one = live.feeds.filter { $0.id == only }
        return one.isEmpty ? live.feeds : one
    }

    private var tiles: some View {
        GeometryReader { space in
            let plan = arrange(shown.count, width: space.size.width, height: space.size.height, least: least)
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: gap), count: plan.columns), spacing: gap) {
                    ForEach(shown) { feed in
                        TileView(live: live, feed: feed, isAlone: live.feeds.count == 1, isFull: shown.count == 1) {
                            only = only == nil ? feed.id : nil
                            // Feeds may be buttons all over: a name always brings up the bar.
                            showBar()
                        }
                        #if os(iOS)
                        // A signage page keeps a tap to itself.
                        .simultaneousGesture(TapGesture().onEnded { showBar() }, including: feed.stream == "signage" ? .all : .subviews)
                        #endif
                        .frame(height: max(120, plan.row - (shown.count > plan.columns ? gap : 0)))
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }

    private var bar: some View {
        HStack(spacing: 12) {
            Circle().fill(live.link == .open ? Tone.good.ink : Tone.warn.ink).frame(width: 10, height: 10)
            status.font(.footnote).foregroundStyle(Color.words).lineLimit(2)
            Spacer(minLength: 0)
            Button("Feeds") { live.isChoosing = true }.buttonStyle(.bordered).tint(Color.main)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(Color.panel.opacity(0.95), in: .rect(cornerRadius: 12))
        .padding(8)
        .frame(maxHeight: .infinity, alignment: .bottom)
        .transition(.opacity)
    }

    private var status: Text { LinkWords.text(live) }
}

private enum LinkWords {
    @MainActor static func text(_ live: Live) -> Text {
        switch live.link {
        case .open: live.name.isEmpty ? Text("Connected to \(live.relay.name)") : Text("Connected to \(live.relay.name) as \(live.name)")
        case .searching: Text("Connecting to \(live.relay.name)")
        case .away(let why): Text(why)
        }
    }
}

// MARK: - one feed

private struct TileView: View {
    @ObservedObject var live: Live
    let feed: Feed
    let isAlone: Bool
    let isFull: Bool
    let grow: () -> Void

    var body: some View {
        Group {
            switch feed.stream {
            case "video": VideoTile(live: live, feed: feed, head: head)
            case "signage": SignageTile(live: live, feed: feed, channel: live.channel(feed) ?? Self.none, head: head)
            case "talk": TalkTile(live: live, feed: feed, head: head)
            default: FaceTile(live: live, feed: feed, channel: live.channel(feed) ?? Self.none, isFull: isFull, head: head)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.ground)
        .clipShape(.rect(cornerRadius: isAlone ? 0 : 10))
    }

    /// For a feed with nothing to read, or before there is.
    private static let none = Channel()

    private func head(_ title: String, _ note: String, _ tone: Tone) -> AnyView {
        AnyView(Head(title: title, note: note, tone: tone, scale: live.scale, grow: isAlone ? nil : grow, isFull: isFull))
    }
}

/// A feed's name, and what is to be known about it. Pressing it gives the feed the whole screen, or gives it back.
private struct Head: View {
    let title: String
    let note: String
    let tone: Tone
    let scale: Double
    let grow: (() -> Void)?
    let isFull: Bool

    var body: some View {
        if let grow {
            Button(action: grow) { words }
                .buttonStyle(HeadButton())
                .accessibilityHint(isFull ? Text("Shows every feed") : Text("Shows only this feed"))
        } else {
            words
                #if os(tvOS)
                // Something for the remote to be on.
                .focusable()
                #endif
        }
    }

    private var words: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                name.lineLimit(1)
                Spacer(minLength: 0)
                about.lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 2) {
                name.lineLimit(1)
                about.lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, basis * 0.8)
        .padding(.vertical, basis * 0.4)
        .contentShape(.rect)
    }

    private var name: some View { Text(verbatim: title).font(.system(size: basis * 0.95 * scale, weight: .semibold)).foregroundStyle(Color.words) }

    @ViewBuilder private var about: some View {
        if !note.isEmpty { Text(verbatim: note).font(.system(size: basis * 0.85 * scale)).foregroundStyle(tone.ink) }
    }
}

private struct HeadButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration) }

    private struct Row: View {
        let configuration: Configuration
        @Environment(\.isFocused) private var focused

        var body: some View {
            configuration.label
                .background((focused || configuration.isPressed) ? Color.edge : .clear, in: .rect(cornerRadius: 8))
                .overlay { if focused { RoundedRectangle(cornerRadius: 8).stroke(Color.main, lineWidth: 3) } }
        }
    }
}

private struct FaceTile: View {
    @ObservedObject var live: Live
    let feed: Feed
    @ObservedObject var channel: Channel
    let isFull: Bool
    let head: (String, String, Tone) -> AnyView

    var body: some View {
        // Clocks and countdowns move between Relay's messages.
        TimelineView(.periodic(from: .now, by: 0.5)) { _ in
            let shown = face(feed, channel.heard, live.around(feed), now: clockNow)
            VStack(spacing: 0) {
                head(shown.title, shown.note, shown.flood == nil ? shown.noteTone : .plain)
                FaceView(face: shown, scale: live.scale, isFull: isFull) { live.press($0, feed) }
            }
            .background(shown.flood?.flood ?? .clear)
        }
    }
}

/// Draws a face. Everything it knows about a feed is in the face.
struct FaceView: View {
    let face: Face
    let scale: Double
    let isFull: Bool
    let press: (Act) -> Void
    @State private var opened: String?
    @State private var asked: Asked?

    private struct Asked: Identifiable {
        var id: String { words }
        var words: String
        var act: Act
    }

    var body: some View {
        GeometryReader { space in
            VStack(spacing: basis * 0.6) {
                if let captions = face.captions {
                    CaptionsView(captions: captions, size: captionSize(space.size), isRightToLeft: face.rightToLeft, isFull: isFull)
                } else {
                    parts(space.size)
                }
                if !face.actions.isEmpty {
                    HStack(spacing: basis * 0.6) {
                        ForEach(face.actions) { cell in
                            Button { tap(cell) } label: {
                                Text(verbatim: cell.title).font(.system(size: basis * scale, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.6)
                                    .frame(maxWidth: .infinity, minHeight: basis * 2.6)
                            }
                            .buttonStyle(TileButton(fill: cell.lit ? Color(hex: 0x166534) : .panel, isLit: cell.lit))
                        }
                    }
                }
            }
            .padding(basis * 0.6)
            .frame(width: space.size.width, height: space.size.height)
        }
        .confirmationDialog(asked?.words ?? "", isPresented: Binding { asked != nil } set: { if !$0 { asked = nil } }, titleVisibility: .visible, presenting: asked) { asked in
            Button("Yes") { press(asked.act) }
            Button("No", role: .cancel) {}
        }
    }

    private func captionSize(_ space: CGSize) -> Double { min(max(basis * 1.2, space.width / 22), space.height / 5) * scale }

    /// A press that others see or feel is asked about first.
    private func tap(_ cell: Cell) {
        guard let act = cell.act else { return }
        switch act {
        case .service(_, let ask?): asked = Asked(words: ask, act: act)
        case .page: asked = Asked(words: String(localized: "Page the parents of \(cell.title)?"), act: act)
        case .arrived: asked = Asked(words: String(localized: "Has a parent of \(cell.title) arrived?"), act: act)
        default: press(act)
        }
    }

    private var listed: Bool {
        face.parts.contains {
            switch $0 {
            case .rows, .tiles: true
            default: false
            }
        }
    }

    @ViewBuilder private func parts(_ space: CGSize) -> some View {
        let each = Array(face.parts.enumerated())
        let bigs = face.parts.filter { if case .big = $0 { true } else { false } }.count
        if listed {
            // A list that moves by itself must not take the time left with it.
            let above = face.current == nil ? 0 : bigs
            ForEach(each.prefix(above), id: \.offset) { draw($0.element, space, most: space.height * 0.25) }
            ScrollViewReader { reader in
                ScrollView {
                    VStack(spacing: basis * 0.6) { ForEach(each.dropFirst(above), id: \.offset) { draw($0.element, space, most: space.height * 0.32) } }
                }
                .scrollBounceBehavior(.basedOnSize)
                .onChange(of: face.current, initial: true) { _, now in
                    if let now { withAnimation { reader.scrollTo(now, anchor: .center) } }
                }
            }
        } else {
            VStack(spacing: basis * 0.4) { ForEach(each, id: \.offset) { draw($0.element, space, most: space.height / Double(max(1, bigs)) * 0.8) } }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder private func draw(_ part: Part, _ space: CGSize, most: Double) -> some View {
        switch part {
        case .big(let text, let tone):
            let size = max(basis * 1.4, min(most, space.width / (Double(max(4, text.count)) * 0.62)))
            Text(verbatim: text).font(.system(size: size, weight: .bold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.3)
                .foregroundStyle(face.flood == nil ? tone.ink : .white).frame(maxWidth: .infinity)
        case .words(let text, let tone):
            Text(verbatim: text).font(.system(size: min(space.width / 14, space.height / 5) * scale, weight: .semibold)).minimumScaleFactor(0.25)
                .multilineTextAlignment(.center).foregroundStyle(tone.ink).frame(maxWidth: .infinity)
        case .text(let text, let tone):
            Text(verbatim: text).font(.system(size: basis * 1.1 * scale)).multilineTextAlignment(.center).foregroundStyle(tone.ink)
                .minimumScaleFactor(0.5).frame(maxWidth: .infinity)
        case .bars(let bars):
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(bars.enumerated()), id: \.offset) { _, bar in
                    Rectangle().fill(Color.main).frame(height: max(2, bar * space.height * 0.3))
                }
            }
            .frame(height: space.height * 0.3, alignment: .bottom)
            .accessibilityHidden(true)
        case .rows(let cells):
            VStack(spacing: basis * 0.3) { ForEach(cells) { row($0) } }
        case .tiles(let cells):
            LazyVGrid(columns: [GridItem(.adaptive(minimum: basis * 8 * max(0.8, scale)), spacing: basis * 0.6)], spacing: basis * 0.6) {
                ForEach(cells) { tile($0) }
            }
        }
    }

    @ViewBuilder private func row(_ cell: Cell) -> some View {
        let label = VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: cell.title).font(.system(size: basis * scale, weight: .semibold)).foregroundStyle(cell.tone == .quiet ? Color.quiet : .words)
                    if !cell.sub.isEmpty {
                        Text(verbatim: cell.sub).font(.system(size: basis * 0.85 * scale)).foregroundStyle(cell.tone == .plain ? Color.quiet : cell.tone.ink)
                    }
                }
                Spacer(minLength: 0)
                if !cell.value.isEmpty {
                    Text(verbatim: cell.value).font(.system(size: basis * scale).monospacedDigit()).foregroundStyle(cell.act == nil ? cell.tone.ink : Color.main)
                }
            }
            if opened == cell.id {
                Text(verbatim: cell.more).font(.system(size: basis * 0.9 * scale)).foregroundStyle(Color.words)
            } else if !cell.more.isEmpty {
                Text("Has notes").font(.system(size: basis * 0.75 * scale)).foregroundStyle(Tone.info.ink)
            }
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, minHeight: basis * 1.6, alignment: .leading)
        .padding(.horizontal, basis * 0.6)
        .padding(.vertical, basis * 0.3)
        Group {
            if cell.act != nil || !cell.more.isEmpty {
                Button {
                    if cell.act != nil { tap(cell) } else { opened = opened == cell.id ? nil : cell.id }
                } label: { label }
                    .buttonStyle(TileButton(fill: cell.lit ? Color(hex: 0x14532D) : .panel, isLit: cell.lit))
            } else {
                label.background(cell.lit ? Color(hex: 0x14532D) : .panel, in: .rect(cornerRadius: 8))
                    #if os(tvOS)
                    // The remote scrolls by moving from row to row.
                    .focusable(isFull)
                    #endif
                    .accessibilityElement(children: .combine)
            }
        }
        .id(cell.id)
    }

    @ViewBuilder private func tile(_ cell: Cell) -> some View {
        let dark = cell.fill.map(isLight) ?? false
        let label = VStack(alignment: .leading, spacing: 4) {
            if !cell.value.isEmpty { Text(verbatim: cell.value).font(.system(size: basis * 0.75 * scale).monospacedDigit()).opacity(0.85) }
            Text(verbatim: cell.title).font(.system(size: basis * scale, weight: .semibold)).lineLimit(3)
            if !cell.sub.isEmpty {
                Text(verbatim: cell.sub).font(.system(size: basis * 0.8 * scale)).foregroundStyle(cell.fill == nil ? cell.tone.ink : dark ? .black : .white).lineLimit(4)
            }
        }
        .foregroundStyle(dark ? Color.black : .words)
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, minHeight: basis * 3.4, alignment: .leading)
        .padding(basis * 0.6)
        let fill = cell.fill.map { Color(hex: $0) } ?? (cell.lit ? cell.tone.flood : .panel)
        if cell.act != nil {
            Button { tap(cell) } label: { label }.buttonStyle(TileButton(fill: fill, isLit: cell.lit))
        } else {
            label.background(fill, in: .rect(cornerRadius: 8))
                #if os(tvOS)
                .focusable(isFull)
                #endif
                .accessibilityElement(children: .combine)
        }
    }

    /// Whether black words are easier to read on it than white ones.
    private func isLight(_ rgb: UInt32) -> Bool {
        func part(_ shift: UInt32) -> Double { pow(Double(rgb >> shift & 0xFF) / 255, 2.2) }
        return 0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0) > 0.18
    }
}

private struct TileButton: ButtonStyle {
    let fill: Color
    let isLit: Bool

    func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration, fill: fill, isLit: isLit) }

    private struct Row: View {
        let configuration: Configuration
        let fill: Color
        let isLit: Bool
        @Environment(\.isFocused) private var focused

        var body: some View {
            configuration.label
                .foregroundStyle(Color.words)
                .background(fill, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).stroke(focused ? Color.main : isLit ? Color.words : Color.edge, lineWidth: focused ? 5 : isLit ? 3 : 1) }
                .opacity(configuration.isPressed ? 0.6 : 1)
                .contentShape(.rect)
        }
    }
}

private struct CaptionsView: View {
    let captions: Captions
    let size: Double
    let isRightToLeft: Bool
    let isFull: Bool

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: size * 0.35) {
                ForEach(isFull ? captions.lines : captions.lines.suffix(40)) { Text(verbatim: $0.text).foregroundStyle(Color.words.opacity(0.85)) }
                if !captions.open.isEmpty { Text(verbatim: captions.open).foregroundStyle(Color.words) }
            }
            .font(.system(size: size, weight: .medium))
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .defaultScrollAnchor(.bottom)
        .environment(\.layoutDirection, isRightToLeft ? .rightToLeft : .leftToRight)
        .overlay { if captions.lines.isEmpty, captions.open.isEmpty { Text("Nothing has been said yet").font(.system(size: basis * 1.1)).foregroundStyle(Color.quiet) } }
    }
}

// MARK: - pictures

/// A camera, in its own shape.
private struct VideoTile: View {
    @ObservedObject var live: Live
    let feed: Feed
    let head: (String, String, Tone) -> AnyView
    @State private var picture: UIImage?
    @State private var words: LocalizedStringKey? = "Connecting to Relay"

    var body: some View {
        VStack(spacing: 0) {
            head(title(feed, live.offers), "", .quiet)
            ZStack {
                Color.black
                if let picture { Image(uiImage: picture).resizable().scaledToFit().accessibilityLabel(Text(verbatim: title(feed, live.offers))) }
                if let words { Text(words).font(.system(size: basis * 1.1)).foregroundStyle(Color.words).padding().background(.black.opacity(0.6)) }
            }
        }
        .task(id: "\(feed.id) \(live.relay.viewer ?? 0)") { await follow() }
    }

    private func follow() async {
        guard let port = live.relay.viewer, let url = Address(host: live.relay.address.host, port: port).url("/panel-video/\(feed.raw["video"].id)?whole=1") else { return }
        var wait = 1.0
        while !Task.isCancelled {
            let reader = Held(PictureReader())
            var why: LocalizedStringKey = "Relay is offline or this device is not connected"
            // Only the newest picture counts: a slow device skips some, it does not fall behind.
            for await event in Flow.open(url, silence: 15, keep: .bufferingNewest(1), read: { data in reader.with { $0.read(data) } }) {
                switch event {
                case .status(200): break
                case .status: why = "This video is not available now"
                case .item(let jpeg):
                    guard let fresh = await UIImage(data: jpeg)?.byPreparingForDisplay() else { continue }
                    picture = fresh
                    words = nil
                    wait = 1
                }
            }
            if Task.isCancelled { return }
            words = why
            try? await Task.sleep(for: .seconds(wait))
            wait = min(wait * 2, 15)
        }
    }
}

/// Another signage screen, played live by this app's own player.
private struct SignageTile: View {
    @ObservedObject var live: Live
    let feed: Feed
    @ObservedObject var channel: Channel
    let head: (String, String, Tone) -> AnyView

    var body: some View {
        let said = channel.heard.message, name = said["name"].text.isEmpty ? title(feed, live.offers) : said["name"].text
        VStack(spacing: 0) {
            head(name, "", .quiet)
            if let path = said["path"].string, isScreenPath(path), let port = said["port"].number {
                Playing(make: live.makePlayer, address: Address(host: live.relay.address.host, port: Int(port)), path: path)
            } else {
                Text(words(said)).font(.system(size: basis * 1.1)).foregroundStyle(Color.quiet).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private func words(_ said: Json) -> LocalizedStringKey {
        if channel.heard.link == .refused { return "Signage is off in Relay" }
        if said["state"].text == "gone" { return "This screen is no longer in Relay" }
        return channel.heard.link == .lost ? "Relay is offline or this device is not connected" : "Connecting to Relay"
    }

    private struct Playing: UIViewRepresentable {
        let make: @MainActor () -> Player
        let address: Address
        let path: String

        func makeCoordinator() -> Player { make() }

        func makeUIView(context: Context) -> UIView { context.coordinator.view }

        func updateUIView(_ view: UIView, context: Context) { context.coordinator.show(address, path) }

        static func dismantleUIView(_ view: UIView, coordinator: Player) { coordinator.stop() }
    }
}

// MARK: - talking

private struct TalkTile: View {
    @ObservedObject var live: Live
    let feed: Feed
    let head: (String, String, Tone) -> AnyView

    var body: some View {
        let talking = live.talking.flatMap { $0.feed == feed.id ? $0 : nil }
        VStack(spacing: 0) {
            head(title(feed, live.offers), "", .quiet)
            #if os(iOS)
            if feed.raw["lane"].text == "intercom" {
                sorry("This app cannot join the intercom. Use the Relay crew app for it.")
            } else {
                let held = talking?.held == true
                VStack(spacing: basis) {
                    Text(held ? "Let go to send" : "Hold to talk")
                        .font(.system(size: basis * 1.4 * live.scale, weight: .bold))
                        .foregroundStyle(held ? Color.white : .words)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(held ? Tone.bad.flood : .panel, in: .rect(cornerRadius: 12))
                        .overlay { RoundedRectangle(cornerRadius: 12).stroke(held ? Color.white : .edge, lineWidth: held ? 4 : 1) }
                        .contentShape(.rect)
                        .gesture(DragGesture(minimumDistance: 0).onChanged { _ in if live.talking?.held != true, !done { live.hold(feed); done = true } }
                            .onEnded { _ in live.letGo(); done = false })
                        // VoiceOver cannot hold: one tap starts, the next ends.
                        .accessibilityElement()
                        .accessibilityLabel(held ? Text("Stop talking") : Text("Talk"))
                        .accessibilityAddTraits(.isButton)
                        .accessibilityAction { held ? live.letGo() : live.hold(feed) }
                    Text(verbatim: talking?.words ?? " ").font(.system(size: basis * live.scale)).foregroundStyle(Color.words).multilineTextAlignment(.center)
                }
                .padding(basis * 0.6)
                .onDisappear { live.letGo() }
            }
            #else
            sorry("Apple TV gives apps no microphone. Talk from an iPhone, an iPad or a panel.")
            #endif
        }
    }

    /// One press is one talk, also when Relay ended it before the finger was up.
    @State private var done = false

    private func sorry(_ words: LocalizedStringKey) -> some View {
        Text(words).font(.system(size: basis * 1.1)).foregroundStyle(Color.quiet).multilineTextAlignment(.center).padding().frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

// MARK: - alerts and messages

private struct NoticesView: View {
    @ObservedObject var live: Live
    @Environment(\.accessibilityReduceMotion) private var steady

    var body: some View {
        let whole = live.notices.last { !$0.banner }
        ZStack(alignment: .top) {
            if let whole { full(whole).id("\(whole.isAlert)\(whole.id)") } else { banners }
        }
    }

    private func colours(_ level: Notice.Level) -> (ground: Color, ink: Color) {
        let flashed = !steady && isFlashed(level, now: clockNow)
        switch level {
        case .info: return (Color(hex: 0x1F52C2), .white)
        case .attention: return flashed ? (Color(hex: 0x1A1204), Color(hex: 0xF5B342)) : (Color(hex: 0xF5B342), Color(hex: 0x111111))
        case .urgent: return flashed ? (.white, Color(hex: 0xB00000)) : (Color(hex: 0xE00000), .white)
        }
    }

    private func full(_ notice: Notice) -> some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { _ in
            let look = colours(notice.level)
            FocusedButton { live.close(notice) } label: {
                VStack(spacing: basis) {
                    Text(verbatim: notice.text).font(.system(size: basis * 5, weight: .bold)).minimumScaleFactor(0.2)
                    if !notice.from.isEmpty { Text("From \(notice.from)").font(.system(size: basis * 1.6)) }
                    #if os(tvOS)
                    Text("Press the remote to say you saw it").font(.system(size: basis))
                    #else
                    Text("Tap to say you saw it").font(.system(size: basis))
                    #endif
                }
                .multilineTextAlignment(.center)
                .foregroundStyle(look.ink)
                .padding(basis * 2)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(look.ground)
                .contentShape(.rect)
            }
            .ignoresSafeArea()
        }
    }

    private var banners: some View {
        VStack(spacing: 8) {
            ForEach(live.notices, id: \.id) { notice in
                TimelineView(.periodic(from: .now, by: 0.5)) { _ in
                    let look = colours(notice.level)
                    Button { live.close(notice) } label: {
                        VStack(spacing: 2) {
                            Text(verbatim: notice.text).font(.system(size: basis * 1.5, weight: .bold))
                            if !notice.from.isEmpty { Text("From \(notice.from)").font(.system(size: basis * 0.9)) }
                        }
                        .multilineTextAlignment(.center)
                        .foregroundStyle(look.ink)
                        .frame(maxWidth: .infinity)
                        .padding(basis * 0.8)
                        .background(look.ground, in: .rect(cornerRadius: 10))
                    }
                    .buttonStyle(Bare())
                }
            }
        }
        .padding(.horizontal, 8)
    }
}

/// Nothing drawn around it, on a TV either.
private struct Bare: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { configuration.label.opacity(configuration.isPressed ? 0.7 : 1) }
}

/// Takes the remote's focus when it appears.
private struct FocusedButton<Label: View>: View {
    let pressed: () -> Void
    @ViewBuilder let label: () -> Label
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: pressed, label: label).buttonStyle(Bare()).focused($focused).onAppear { focused = true }
    }
}

// MARK: - choosing

private struct FeedPicker: View {
    @ObservedObject var live: Live
    let openMenu: () -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: basis * 0.7) {
                Text("What this display shows").font(.largeTitle.bold()).foregroundStyle(Color.words).accessibilityAddTraits(.isHeader)
                LinkWords.text(live).font(.body).foregroundStyle(live.link == .open ? Color.quiet : Tone.warn.ink)
                if live.isLocked { locked } else { choices }
                if !live.feeds.isEmpty { button(Text("Done"), isOn: nil) { live.isChoosing = false } }
                button(Text("Menu"), isOn: nil, openMenu)
            }
            .padding(basis * 1.6)
            .frame(maxWidth: 1100, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .background(Color.ground.ignoresSafeArea())
    }

    @ViewBuilder private var locked: some View {
        if live.hasLockPin {
            Text("This display is locked. Enter its PIN to change what it shows.").foregroundStyle(Color.quiet)
            Entry(label: "PIN", digits: true, problem: live.problem, go: "Unlock") { live.unlock($0) }.frame(maxWidth: 760)
        } else {
            Text("This display is locked. What it shows is chosen on Relay's Panels page.").foregroundStyle(Color.quiet)
        }
    }

    @ViewBuilder private var choices: some View {
        Text("Choose as many as you like. They share the screen, and pressing the name of one gives it all of it.").foregroundStyle(Color.quiet)
        let groups = RelaySignage.choices(live.offers, live.allowed, canTalk: live.canTalk)
        let offered = Set(groups.flatMap(\.feeds).map(\.id))
        // Still ticked, but no longer offered: a language that is not live, a camera that is off.
        let others = live.feeds.filter { !offered.contains($0.id) }
        ForEach(groups + (others.isEmpty ? [] : [Choices(title: "Not offered now", feeds: others)])) { group in
            Text(verbatim: group.title).font(.headline).foregroundStyle(Color.words).padding(.top, basis * 0.6).accessibilityAddTraits(.isHeader)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: basis * 14), spacing: basis * 0.6)], spacing: basis * 0.6) {
                ForEach(group.feeds) { feed in
                    button(Text(verbatim: title(feed, live.offers)), isOn: live.isShown(feed)) { live.toggle(feed) }
                }
            }
        }
        Text("Size of the words").font(.headline).foregroundStyle(Color.words).padding(.top, basis * 0.6).accessibilityAddTraits(.isHeader)
        HStack(spacing: basis * 0.6) {
            button(Text("Smaller"), isOn: nil) { live.scale = max(0.6, live.scale - 0.1) }
            Text(live.scale, format: .percent.precision(.fractionLength(0))).font(.headline).foregroundStyle(Color.words).frame(minWidth: basis * 4)
            button(Text("Larger"), isOn: nil) { live.scale = min(3, live.scale + 0.1) }
        }
    }

    private func button(_ text: Text, isOn: Bool?, _ pressed: @escaping () -> Void) -> some View {
        Button {
            live.touched()
            pressed()
        } label: {
            HStack(spacing: 12) {
                if let isOn { Image(systemName: isOn ? "checkmark.circle.fill" : "circle").foregroundStyle(isOn ? Color.main : .quiet) }
                text.lineLimit(2).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .font(.system(size: basis, weight: .semibold))
            .padding(.horizontal, basis * 0.8)
            .frame(maxWidth: .infinity, minHeight: basis * 2.8)
        }
        .buttonStyle(TileButton(fill: .panel, isLit: false))
        .accessibilityAddTraits(isOn == true ? .isSelected : [])
    }
}
