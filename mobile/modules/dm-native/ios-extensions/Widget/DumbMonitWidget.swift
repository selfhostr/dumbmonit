import SwiftUI
import UIKit
import WidgetKit

// Home screen widget: global status, open alert count, top 3 alerts. The app
// writes the data (`updateWidgetSnapshot`) into the App Group and reloads the
// timeline; the widget never talks to the network. Copied into the widget
// target by `plugins/with-dm-native.js`, along with WidgetSnapshot.swift.

struct DmEntry: TimelineEntry {
  let date: Date
  let snapshot: WidgetSnapshot?
}

struct DmProvider: TimelineProvider {
  func placeholder(in context: Context) -> DmEntry {
    DmEntry(date: Date(), snapshot: .sample)
  }

  func getSnapshot(in context: Context, completion: @escaping (DmEntry) -> Void) {
    completion(DmEntry(date: Date(), snapshot: context.isPreview ? (WidgetStore.load() ?? .sample) : WidgetStore.load()))
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<DmEntry>) -> Void) {
    let entry = DmEntry(date: Date(), snapshot: WidgetStore.load())
    // Fresh data comes from the app; the periodic refresh only ages the "updated" line.
    completion(Timeline(entries: [entry], policy: .after(Date().addingTimeInterval(30 * 60))))
  }
}

private enum Look {
  static func color(_ status: String?) -> Color {
    switch status {
    case "ok": return Color(red: 0.13, green: 0.59, blue: 0.33)
    case "warning", "info": return Color(red: 0.85, green: 0.47, blue: 0.02)
    case "critical": return Color(red: 0.80, green: 0.15, blue: 0.15)
    default: return .secondary
    }
  }

  /// Status is never colour-only: a symbol goes with it.
  static func symbol(_ status: String?) -> String {
    switch status {
    case "ok": return "checkmark.circle.fill"
    case "warning", "info": return "exclamationmark.triangle.fill"
    case "critical": return "xmark.octagon.fill"
    default: return "questionmark.circle"
    }
  }

  static func label(_ snapshot: WidgetSnapshot) -> String {
    if let label = snapshot.statusLabel, !label.isEmpty { return label }
    switch snapshot.status {
    case "ok": return "All good"
    case "warning": return "Warning"
    case "critical": return "Critical"
    default: return "Unknown"
    }
  }

  static func alertsURL(_ id: String? = nil) -> URL {
    guard let id, let segment = id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) else {
      return URL(string: "dumbmonit://alerts")!
    }
    return URL(string: "dumbmonit://alerts/\(segment)") ?? URL(string: "dumbmonit://alerts")!
  }
}

struct DmWidgetView: View {
  @Environment(\.widgetFamily) private var family
  let entry: DmEntry

  var body: some View {
    Group {
      if let snapshot = entry.snapshot {
        if family == .systemMedium {
          HStack(alignment: .top, spacing: 12) {
            summary(snapshot)
            Divider()
            alertList(snapshot)
          }
        } else {
          summary(snapshot)
        }
      } else {
        VStack(alignment: .leading, spacing: 6) {
          Text("DumbMonit").font(.headline)
          Text("Open the app to connect a server.").font(.caption).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      }
    }
    .widgetURL(Look.alertsURL())
    .widgetBackground()
  }

  private func summary(_ snapshot: WidgetSnapshot) -> some View {
    VStack(alignment: .leading, spacing: 4) {
      Label {
        Text(Look.label(snapshot)).font(.subheadline.weight(.semibold)).lineLimit(2)
      } icon: {
        Image(systemName: Look.symbol(snapshot.status)).foregroundStyle(Look.color(snapshot.status))
      }
      Spacer(minLength: 0)
      Text("\(snapshot.openAlerts)").font(.system(size: 34, weight: .bold, design: .rounded)).monospacedDigit()
      Text(snapshot.labels?.openAlerts ?? "open alerts").font(.caption).foregroundStyle(.secondary)
      if let updatedAt = snapshot.updatedAt {
        let date = Date(timeIntervalSince1970: updatedAt / 1000)
        HStack(spacing: 3) {
          Text(snapshot.labels?.updated ?? "Updated")
          Text(date, style: .relative)
        }
        .font(.caption2).foregroundStyle(.secondary).lineLimit(1)
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
  }

  private func alertList(_ snapshot: WidgetSnapshot) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      if snapshot.alerts.isEmpty {
        Text(snapshot.labels?.noAlerts ?? "No open alerts").font(.caption).foregroundStyle(.secondary)
      }
      ForEach(Array(snapshot.alerts.prefix(3).enumerated()), id: \.offset) { _, alert in
        Link(destination: Look.alertsURL(alert.id)) {
          HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: Look.symbol(alert.severity == "critical" ? "critical" : "warning"))
              .font(.caption2)
              .foregroundStyle(Look.color(alert.severity ?? "warning"))
            VStack(alignment: .leading, spacing: 0) {
              Text(alert.title).font(.caption.weight(.medium)).lineLimit(1)
              if let target = alert.target, !target.isEmpty {
                Text(target).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
              }
            }
          }
        }
      }
      Spacer(minLength: 0)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
  }
}

private extension View {
  @ViewBuilder
  func widgetBackground() -> some View {
    if #available(iOSApplicationExtension 17.0, *) {
      containerBackground(for: .widget) { Color(.systemBackground) }
    } else {
      padding().background(Color(.systemBackground))
    }
  }
}

@main
struct DumbMonitWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: WidgetStore.kind, provider: DmProvider()) { entry in
      DmWidgetView(entry: entry)
    }
    .configurationDisplayName("DumbMonit")
    .description("Global status and open alerts.")
    .supportedFamilies([.systemSmall, .systemMedium])
  }
}
