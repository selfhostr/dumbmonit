import Foundation

/// Data shown by the home screen widget, written by the app through
/// `updateWidgetSnapshot` into the App Group's UserDefaults. Self-contained:
/// the widget target compiles this file alone.
struct WidgetSnapshot: Codable, Equatable {
  struct Alert: Codable, Equatable {
    var id: String
    var title: String
    var severity: String?
    var target: String?
  }

  struct Labels: Codable, Equatable {
    var openAlerts: String?
    var noAlerts: String?
    var updated: String?
  }

  /// ok | warning | critical | unknown
  var status: String
  var statusLabel: String?
  var openAlerts: Int
  var alerts: [Alert]
  /// Unix milliseconds.
  var updatedAt: Double?
  var serverName: String?
  var labels: Labels?

  static let sample = WidgetSnapshot(
    status: "warning", statusLabel: "1 problem", openAlerts: 1,
    alerts: [Alert(id: "sample", title: "Disk /volume1 above 95 %", severity: "warning", target: "nas01")],
    updatedAt: nil, serverName: nil, labels: nil
  )
}

enum WidgetStore {
  static let key = "widget.snapshot"
  static let kind = "DumbMonitWidget"

  private static var defaults: UserDefaults? {
    let group = (Bundle.main.object(forInfoDictionaryKey: "DmAppGroup") as? String) ?? "group.io.selfhostr.dumbmonit"
    return UserDefaults(suiteName: group)
  }

  static func decode(_ json: Data) -> WidgetSnapshot? {
    try? JSONDecoder().decode(WidgetSnapshot.self, from: json)
  }

  /// Validates then stores the JSON; false when it is not a snapshot.
  @discardableResult
  static func save(json: String) -> Bool {
    let data = Data(json.utf8)
    guard decode(data) != nil, let defaults else { return false }
    defaults.set(data, forKey: key)
    return true
  }

  static func load() -> WidgetSnapshot? {
    guard let data = defaults?.data(forKey: key) else { return nil }
    return decode(data)
  }
}
