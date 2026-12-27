import SwiftUI
import UserNotifications
import WatchConnectivity
import WatchKit
import WidgetKit

@main
struct RelayWatchApp: App {
  @StateObject private var phone = Phone()

  var body: some Scene {
    WindowGroup {
      ContentView()
        .environmentObject(phone)
        // For the buzz when the camera goes live with the wrist down.
        .task { _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) }
    }
    // Woken by the phone: long enough for what it sent to be taken in.
    .backgroundTask(.watchConnectivity) { try? await Task.sleep(for: .seconds(2)) }
  }
}

/// The line to the phone, which does everything: the watch holds no sign-in and no microphone.
final class Phone: NSObject, ObservableObject, WCSessionDelegate {
  @Published var state = CrewState.kept()
  @Published var reachable = false

  override init() {
    super.init()
    WCSession.default.delegate = self
    WCSession.default.activate()
  }

  /// `queued`: hand it over later if the phone cannot be reached now. Never for Talk.
  func send(_ command: [String: Any], queued: Bool = false) {
    guard let data = try? JSONSerialization.data(withJSONObject: command), let json = String(data: data, encoding: .utf8) else { return }
    let body = ["command": json]
    let session = WCSession.default
    if session.isReachable {
      session.sendMessage(body, replyHandler: nil) { _ in if queued { session.transferUserInfo(body) } }
    } else if queued {
      session.transferUserInfo(body)
    }
  }

  private func take(_ body: [String: Any]) {
    guard let json = body["state"] as? String, let next = CrewState.read(json) else { return }
    DispatchQueue.main.async {
      // Deliveries arrive by several roads, not always in order.
      if let old = self.state, next.at < old.at { return }
      let newPage = next.pages.contains { page in !(self.state?.pages.contains { $0.token == page.token } ?? false) }
      // A renewal is not going live again; one after the last was no longer believed is.
      let wentLive = next.onAir && !(self.state.map { $0.onAir && next.heard < $0.until } ?? false)
      let changed = self.state?.onAir != next.onAir || self.state?.camera != next.camera || self.state?.stale != next.stale
      self.state = next
      CrewState.keep(json)
      if wentLive { self.buzz(camera: next.camera) } else if newPage { WKInterfaceDevice.current().play(.retry) }
      if !next.onAir { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["onair"]) }
      if changed || next.onAir { WidgetCenter.shared.reloadAllTimelines() }
    }
  }

  /// An app that is not in front cannot play a haptic itself: a notification taps the wrist for it.
  private func buzz(camera: Int?) {
    if WKApplication.shared().applicationState == .active { return WKInterfaceDevice.current().play(.notification) }
    let content = UNMutableNotificationContent()
    content.title = "ON AIR"
    if let camera { content.body = "Camera \(camera)" }
    content.sound = .default
    UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "onair", content: content, trigger: nil))
  }

  private func reach(_ session: WCSession) {
    let now = session.isReachable
    DispatchQueue.main.async { self.reachable = now }
    if now { send(["type": "sync"]) }
  }

  func session(_ session: WCSession, activationDidCompleteWith activation: WCSessionActivationState, error: Error?) {
    take(session.receivedApplicationContext)
    reach(session)
  }
  func sessionReachabilityDidChange(_ session: WCSession) { reach(session) }
  func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) { take(context) }
  func session(_ session: WCSession, didReceiveMessage message: [String: Any]) { take(message) }
  func session(_ session: WCSession, didReceiveUserInfo userInfo: [String: Any] = [:]) { take(userInfo) }
}

struct ContentView: View {
  @EnvironmentObject private var phone: Phone

  var body: some View {
    if let page = phone.state?.pages.first {
      PageView(page: page)
    } else if phone.state?.signedIn == true {
      ScrollView {
        VStack(spacing: 8) {
          if phone.state?.camera != nil { TallyView() }
          TalkButton()
        }
      }
    } else {
      Text("Open Relay Crew on your iPhone and sign in.").multilineTextAlignment(.center).padding()
    }
  }
}

struct PageView: View {
  @EnvironmentObject private var phone: Phone
  let page: CrewState.Page

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 8) {
        if !page.sender.isEmpty { Text(page.sender).font(.caption) }
        Text(page.message).font(.headline)
        Button("Got it") { phone.send(["type": "confirm", "token": page.token], queued: true) }
      }
    }
  }
}

struct TallyView: View {
  @EnvironmentObject private var phone: Phone

  var body: some View {
    TimelineView(.periodic(from: .now, by: 1)) { context in
      let lamp = Lamp(phone.state, at: context.date)
      VStack {
        Text(lamp.word).font(.title2.bold())
        if let camera = phone.state?.camera { Text("Camera \(camera)").font(.caption) }
      }
      .frame(maxWidth: .infinity)
      .padding(8)
      .background(lamp == .onAir ? Color.red : Color.gray.opacity(0.2), in: RoundedRectangle(cornerRadius: 12))
    }
  }
}

/// Hold to talk, or tap to latch and tap again to stop: the phone decides which, as it does for a headset button.
struct TalkButton: View {
  @EnvironmentObject private var phone: Phone
  @Environment(\.scenePhase) private var scene
  @GestureState private var held = false
  private let beat = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

  private var ready: Bool { phone.reachable && phone.state?.talk == "online" }
  private var words: String {
    if !phone.reachable { return "iPhone not connected" }
    if phone.state?.talk != "online" { return "Join on iPhone" }
    if phone.state?.latched == true { return "Latched" }
    return phone.state?.talking == true ? "Talking" : "Talk"
  }

  var body: some View {
    Text(words)
      .font(.headline)
      .frame(maxWidth: .infinity, minHeight: 60)
      .background(phone.state?.talking == true ? Color.green : Color.blue.opacity(ready ? 1 : 0.3), in: Capsule())
      // A gesture the system takes away resets `held` too, which onEnded would miss.
      .gesture(DragGesture(minimumDistance: 0).updating($held) { _, held, _ in held = true })
      .onChange(of: held) { _, down in if ready || !down { phone.send(["type": "talk", "down": down]) } }
      .onReceive(beat) { _ in if held && ready { phone.send(["type": "talk", "down": true]) } }
      .onChange(of: scene) { _, now in if held && now != .active { phone.send(["type": "talk", "down": false]) } }
      .accessibilityAddTraits(.isButton)
      // VoiceOver cannot hold: a double tap latches, and another stops.
      .accessibilityAction {
        guard ready else { return }
        phone.send(["type": "talk", "down": true])
        phone.send(["type": "talk", "down": false])
      }
  }
}
