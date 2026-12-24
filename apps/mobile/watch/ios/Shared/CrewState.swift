import Foundation

/// What the phone last told the watch (apps/mobile/src/state/watchLink.ts).
struct CrewState: Codable, Equatable {
  struct Page: Codable, Equatable, Identifiable {
    var token: String
    var message: String
    var sender: String
    var sent: Double
    var id: String { token }
  }
  var v: Int
  var signedIn: Bool
  var pages: [Page]
  var camera: Int?
  var onAir: Bool
  var stale: Bool
  var talk: String
  var talking: Bool
  var latched: Bool
  /// The phone's clock, in milliseconds; the watch keeps the same time.
  var at: Double

  /// How long one telling of "on air" is believed. The phone renews it well within this.
  static let believed: TimeInterval = 10
  static let group = "group.com.relay.crew.watch"
  private static let key = "relay.state"

  var heard: Date { Date(timeIntervalSince1970: at / 1000) }
  var until: Date { heard.addingTimeInterval(Self.believed) }

  static func read(_ json: String?) -> CrewState? {
    guard let data = json?.data(using: .utf8) else { return nil }
    return try? JSONDecoder().decode(CrewState.self, from: data)
  }
  static func kept() -> CrewState? { read(UserDefaults(suiteName: group)?.string(forKey: key)) }
  static func keep(_ json: String) { UserDefaults(suiteName: group)?.set(json, forKey: key) }
}

/// What the camera's lamp may claim at a given moment.
enum Lamp {
  case none, onAir, off, unknown

  init(_ state: CrewState?, at date: Date) {
    guard let state, state.signedIn, let _ = state.camera else { self = .none; return }
    if state.onAir { self = date < state.until ? .onAir : .unknown } else { self = state.stale ? .unknown : .off }
  }
  var word: String {
    switch self {
    case .none: "Tally"
    case .onAir: "ON AIR"
    case .off: "Off"
    case .unknown: "No tally"
    }
  }
}
