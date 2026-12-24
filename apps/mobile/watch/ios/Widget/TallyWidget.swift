import SwiftUI
import WidgetKit

@main
struct TallyWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "tally", provider: Provider()) { entry in
      TallyFace(entry: entry).containerBackground(.clear, for: .widget)
    }
    .configurationDisplayName("Tally")
    .description("Whether your camera is on air.")
    .supportedFamilies([.accessoryCircular, .accessoryCorner, .accessoryInline, .accessoryRectangular])
  }
}

struct Entry: TimelineEntry {
  let date: Date
  let lamp: Lamp
  let camera: Int?
}

struct Provider: TimelineProvider {
  func placeholder(in context: Context) -> Entry { Entry(date: .now, lamp: .off, camera: 1) }
  func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) { completion(entry(CrewState.kept(), at: .now)) }
  func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
    let state = CrewState.kept()
    var entries = [entry(state, at: .now)]
    // An "on air" nothing renews stops being claimed.
    if let state, state.onAir, state.until > .now { entries.append(entry(state, at: state.until)) }
    completion(Timeline(entries: entries, policy: .never))
  }
  private func entry(_ state: CrewState?, at date: Date) -> Entry { Entry(date: date, lamp: Lamp(state, at: date), camera: state?.camera) }
}

struct TallyFace: View {
  @Environment(\.widgetFamily) private var family
  let entry: Entry

  private var short: String {
    switch entry.lamp {
    case .onAir: "LIVE"
    case .off: "Off"
    case .unknown, .none: "—"
    }
  }

  var body: some View {
    switch family {
    case .accessoryInline: Text(entry.camera.map { "Cam \($0): \(short)" } ?? "Tally")
    case .accessoryRectangular:
      VStack(alignment: .leading) {
        Text(entry.lamp.word).font(.headline).foregroundStyle(entry.lamp == .onAir ? .red : .primary)
        if let camera = entry.camera { Text("Camera \(camera)") }
      }
    default:
      VStack(spacing: 0) {
        Text(short).font(.headline).foregroundStyle(entry.lamp == .onAir ? .red : .primary)
        if let camera = entry.camera { Text("\(camera)").font(.caption2) }
      }
    }
  }
}
