import SwiftUI

/// Relay's own dark preset (`app/static/tokens.css`).
extension Color {
    init(hex: UInt32) {
        self.init(red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }

    static let ground = Color(hex: 0x09090B)
    static let words = Color(hex: 0xFAFAFA)
    static let quiet = Color(hex: 0xA1A1AA)
    static let panel = Color(hex: 0x18181B)
    static let edge = Color(hex: 0x3F3F46)
    static let main = Color(hex: 0x4ADE80)
    static let onMain = Color(hex: 0x052E16)
}

/// One page of words and buttons, used for everything but the player.
struct CardView: View {
    @ObservedObject var model: Model
    let card: Model.Card

    #if os(tvOS)
    private static let wide: CGFloat = 760
    private static let margin: CGFloat = 80
    #else
    private static let wide: CGFloat = 440
    private static let margin: CGFloat = 32
    #endif

    var body: some View {
        GeometryReader { space in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) { content }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(Self.margin)
                    .frame(minHeight: space.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }

    @ViewBuilder private var content: some View {
        switch card {
        case .find:
            title("Choose your Relay")
            if model.relays.isEmpty { note("Looking for Relay on this network…") }
            note("Relay has to be running on the same network. To play a signage screen, Signage has to be switched on in it.")
            ForEach(model.relays, id: \.self) { relay in
                button(Text(verbatim: "\(relay.name)   \(relay.address.host)")) { model.connect(relay) }
            }
            button("Type the address") { model.typeAddress() }
            button("Try the demo") { model.startDemo() }
        case .address:
            title("Relay's address")
            note("The address of the computer running Relay, such as 192.168.1.20. Add a port only if the Signage page shows one other than 8090.")
            Entry(label: "192.168.1.20", digits: false, problem: model.problem, go: "Connect") { model.enter(address: $0) }
                .frame(maxWidth: Self.wide)
            button("Back") { model.find() }
        case .status(let status):
            Text(status.title).modifier(Title())
            if let code = status.code {
                Text(verbatim: spaced(code))
                    .font(.system(size: 120, weight: .bold, design: .monospaced))
                    .minimumScaleFactor(0.3)
                    .lineLimit(1)
                    .foregroundStyle(Color.main)
                    // Read out letter by letter.
                    .accessibilityLabel(Text(verbatim: code.map(String.init).joined(separator: " ")))
            }
            Text(status.note).modifier(Note())
            note("Or make this device a live display. It shows captions, the service, timers, sound, cameras and more, chosen here or on Relay's Panels page.")
            button("Use as a live display") { model.startLive() }
            button("Connect to another Relay") { model.leaveRelay() }
        case .menu:
            title("Relay Signage")
            if model.isDemo {
                note("Showing the demo. Version \(Model.version).")
            } else {
                note("Connected to \(model.relayName). Version \(Model.version).")
            }
            button("Back to the screen") { model.closeMenu() }
            if model.isDemo {
                button("End the demo") { model.leaveRelay() }
            } else {
                if model.hasPin {
                    button("Remove the PIN") { model.removePin() }
                } else {
                    button("Set a PIN for this menu") { model.choosePin() }
                }
                if model.live == nil {
                    button("Use as a live display") { model.startLive() }
                } else {
                    button("Use as a signage screen") { model.endLive() }
                }
                button("Connect to another Relay") { model.leaveRelay() }
            }
        case .pin:
            title("Enter the PIN")
            Entry(label: "PIN", digits: true, problem: model.problem, go: "OK") { model.enter(pin: $0) }
                .frame(maxWidth: Self.wide)
            button("Back") { model.closeMenu() }
                #if os(tvOS)
                .onExitCommand { model.closeMenu() }
                #endif
        case .newPin:
            title("Choose a PIN")
            note("4 to 8 digits. It is asked for before this menu opens. If it is forgotten, delete the app, install it again and choose your Relay again.")
            Entry(label: "PIN", digits: true, problem: model.problem, go: "OK") { model.enter(newPin: $0) }
                .frame(maxWidth: Self.wide)
            button("Back") { model.backToMenu() }
        }
    }

    private func title(_ text: LocalizedStringKey) -> some View { Text(text).modifier(Title()) }

    private func note(_ text: LocalizedStringKey) -> some View { Text(text).modifier(Note()) }

    private func button(_ text: LocalizedStringKey, _ pressed: @escaping () -> Void) -> some View { button(Text(text), pressed) }

    private func button(_ text: Text, _ pressed: @escaping () -> Void) -> some View {
        Button(action: pressed) { text }
            .buttonStyle(CardButton())
            .frame(maxWidth: Self.wide)
    }
}

private struct Title: ViewModifier {
    func body(content: Content) -> some View {
        content.font(.largeTitle.bold()).foregroundStyle(Color.words).accessibilityAddTraits(.isHeader)
    }
}

private struct Note: ViewModifier {
    func body(content: Content) -> some View {
        content.font(.body).foregroundStyle(Color.quiet).frame(maxWidth: 900, alignment: .leading)
    }
}

/// A row that turns green under the remote or a finger.
private struct CardButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration) }

    private struct Row: View {
        let configuration: Configuration
        @Environment(\.isFocused) private var focused

        var body: some View {
            let lit = focused || configuration.isPressed
            configuration.label
                .font(.headline)
                .foregroundStyle(lit ? Color.onMain : Color.words)
                .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
                .background(lit ? Color.main : Color.panel, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).stroke(lit ? Color.main : Color.edge) }
                .contentShape(.rect)
        }
    }
}

/// A field, what is wrong with what was typed, and the button that takes it.
struct Entry: View {
    let label: LocalizedStringKey
    let digits: Bool
    let problem: LocalizedStringResource?
    let go: LocalizedStringKey
    let entered: (String) -> Void
    @State private var typed = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            field
                .focused($focused)
                .font(.title3)
                .autocorrectionDisabled()
                .submitLabel(.done)
                .onSubmit(send)
                #if os(iOS)
                .textInputAutocapitalization(.never)
                .padding(.horizontal, 20)
                .frame(minHeight: 56)
                .background(Color.panel, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).stroke(focused ? Color.main : Color.edge) }
                .onAppear { focused = true }
                #endif
            if let problem { Text(problem).font(.body).foregroundStyle(Color.words) }
            Button(action: send) { Text(go) }.buttonStyle(CardButton())
        }
    }

    @ViewBuilder private var field: some View {
        if digits {
            SecureField(label, text: $typed).keyboardType(.numberPad).textContentType(.oneTimeCode)
        } else {
            TextField(label, text: $typed).keyboardType(.URL)
        }
    }

    private func send() {
        let what = typed
        if digits { typed = "" }
        entered(what)
        #if os(iOS)
        // Still here means it was wrong, and the keyboard has gone: ready for another try.
        Task { focused = true }
        #endif
    }
}
