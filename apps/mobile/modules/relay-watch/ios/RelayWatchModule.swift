import ExpoModulesCore
import WatchConnectivity

public class RelayWatchModule: Module {
  private lazy var link = WatchLink { [weak self] json in self?.sendEvent("onCommand", ["json": json]) }

  public func definition() -> ModuleDefinition {
    Name("RelayWatch")
    Events("onCommand")

    OnCreate { self.link.activate() }
    OnStartObserving { self.link.listening(true) }
    OnStopObserving { self.link.listening(false) }

    AsyncFunction("send") { (json: String, urgent: Bool) in
      self.link.send(json, urgent: urgent)
    }
  }
}

private final class WatchLink: NSObject, WCSessionDelegate {
  private let deliver: (String) -> Void
  private let queue = DispatchQueue(label: "com.relay.watch")
  /// Commands that woke the app before JavaScript was listening.
  private var waiting: [String] = []
  private var heard = false
  private var last: String?

  init(deliver: @escaping (String) -> Void) {
    self.deliver = deliver
  }

  func activate() {
    guard WCSession.isSupported() else { return }
    WCSession.default.delegate = self
    WCSession.default.activate()
  }

  func listening(_ on: Bool) {
    queue.async {
      self.heard = on
      guard on else { return }
      self.waiting.forEach(self.deliver)
      self.waiting = []
    }
  }

  func send(_ json: String, urgent: Bool) {
    queue.async {
      self.last = json
      self.push(urgent: urgent)
    }
  }

  private func push(urgent: Bool) {
    guard let json = last, WCSession.isSupported() else { return }
    let session = WCSession.default
    guard session.activationState == .activated, session.isPaired, session.isWatchAppInstalled else { return }
    let body = ["state": json]
    try? session.updateApplicationContext(body)
    if session.isReachable { session.sendMessage(body, replyHandler: nil, errorHandler: nil) }
    // The one delivery that wakes a complication; the system allows only so many a day.
    if urgent && session.isComplicationEnabled { session.transferCurrentComplicationUserInfo(body) }
  }

  private func take(_ body: [String: Any]) {
    guard let json = body["command"] as? String, json.utf8.count <= 1024 else { return }
    queue.async {
      if self.heard { self.deliver(json) } else if self.waiting.count < 20 { self.waiting.append(json) }
    }
  }

  func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
    queue.async { self.push(urgent: false) }
  }
  func sessionDidBecomeInactive(_ session: WCSession) {}
  func sessionDidDeactivate(_ session: WCSession) { session.activate() }
  func sessionWatchStateDidChange(_ session: WCSession) { queue.async { self.push(urgent: false) } }
  func session(_ session: WCSession, didReceiveMessage message: [String: Any]) { take(message) }
  func session(_ session: WCSession, didReceiveUserInfo userInfo: [String: Any] = [:]) { take(userInfo) }
}
