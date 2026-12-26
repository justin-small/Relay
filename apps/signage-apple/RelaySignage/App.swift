import AVFoundation
import SwiftUI

@main
struct RelaySignageApp: App {
    @StateObject private var model = Model()
    @Environment(\.scenePhase) private var phase

    init() {
        // A screen with sound plays it whatever the silent switch says.
        try? AVAudioSession.sharedInstance().setCategory(.playback)
    }

    var body: some Scene {
        WindowGroup {
            Screen(model: model)
                .onChange(of: phase, initial: true) { _, now in
                    // A notification or Control Center over the app is `inactive`: the screen plays on under it.
                    if now != .inactive { model.set(active: now == .active) }
                }
        }
    }
}

/// The player with whatever card is over it.
struct Screen: View {
    @ObservedObject var model: Model

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let live = model.live {
                // Kept under a card, so that its feeds do not start again.
                LiveView(live: live) { model.openMenu() }
                    .id(ObjectIdentifier(live))
                    .disabled(model.card != nil)
                    .accessibilityHidden(model.card != nil)
            } else {
                PlayerView(player: model.player, covered: model.card != nil).ignoresSafeArea()
                #if os(iOS)
                if model.card == nil { Touches(model: model).ignoresSafeArea() }
                #endif
            }
            if let card = model.card {
                Color.ground.ignoresSafeArea()
                CardView(model: model, card: card)
            }
            if model.hint { hint }
        }
        .preferredColorScheme(.dark)
        #if os(iOS)
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
        #else
        // Back on the remote opens the menu from the player. In the menu it does what it does everywhere: leaves the app.
        .background { if model.card == nil, model.live == nil { RemoteCatcher(model: model) } }
        #endif
    }

    private var hint: some View {
        VStack {
            Spacer()
            #if os(tvOS)
            Text("Press Back to open the menu")
            #else
            Text("Hold the top left corner to open the menu")
            #endif
        }
        .font(.headline)
        .foregroundStyle(Color.words)
        .padding(48)
        .shadow(color: .black, radius: 6)
        .transition(.opacity)
        .allowsHitTesting(false)
    }
}

private struct PlayerView: UIViewRepresentable {
    let player: Player
    /// Behind a card: VoiceOver must not read it.
    let covered: Bool

    func makeUIView(context: Context) -> UIView { player.view }

    func updateUIView(_ view: UIView, context: Context) { view.accessibilityElementsHidden = covered }
}

#if os(iOS)
/// Takes every touch meant for the player, but not those for a board with buttons. Holding the top left corner opens the menu.
private struct Touches: UIViewRepresentable {
    let model: Model

    func makeUIView(context: Context) -> Catcher { Catcher(model) }

    func updateUIView(_ view: Catcher, context: Context) {}

    final class Catcher: UIView {
        private static let corner: CGFloat = 96
        private let model: Model

        init(_ model: Model) {
            self.model = model
            super.init(frame: .zero)
            let hold = UILongPressGestureRecognizer(target: self, action: #selector(held))
            hold.minimumPressDuration = 1.5
            hold.allowableMovement = 40
            addGestureRecognizer(hold)
            addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
            // VoiceOver cannot hold a corner.
            isAccessibilityElement = true
            accessibilityLabel = String(localized: "Signage")
            accessibilityHint = String(localized: "Opens the menu")
            accessibilityTraits = .button
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { nil }

        override func accessibilityActivate() -> Bool {
            model.openMenu()
            return true
        }

        override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
            !model.player.takesInput || (point.x < Self.corner && point.y < Self.corner)
        }

        @objc private func held(_ hold: UILongPressGestureRecognizer) {
            let at = hold.location(in: self)
            if hold.state == .began, at.x < Self.corner, at.y < Self.corner { model.openMenu() }
        }

        @objc private func tapped() { model.showHint() }
    }
}
#else
/// Something for the remote to be on while the player is up: without focus no press reaches the app.
private struct RemoteCatcher: View {
    let model: Model
    @FocusState private var focused: Bool

    var body: some View {
        Color.clear
            .focusable()
            .focused($focused)
            .onAppear { focused = true }
            .onExitCommand { model.openMenu() }
            .onPlayPauseCommand { model.showHint() }
            .onTapGesture { model.showHint() }
            .accessibilityLabel(Text("Signage"))
            .accessibilityHint(Text("Press Back to open the menu"))
    }
}
#endif
