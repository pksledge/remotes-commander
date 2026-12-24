import Foundation

// What the home screen widget knows: the names of the favourites (or of the first hosts),
// their pictures and colours – no addresses, no user names, no passwords. The app writes
// it into the folder both share; the widget (ios/Widget) only reads. In the app and in
// the widget: nothing but Foundation in here.

struct WidgetHost: Codable, Equatable, Identifiable, Sendable {
    var id: UInt64
    var name: String
    var symbol: String
    var color: Int
    /// Can be woken: a tap wakes it first when it sleeps.
    var wakes: Bool
}

struct WidgetData: Codable, Equatable, Sendable {
    /// Goes along in the widget's links: only they open a connection, not any link a web
    /// page might carry.
    var token = ""
    var hosts: [WidgetHost] = []
    /// Shown are favourites, not just the first hosts.
    var favourites = false

    static let group = "group.com.example.remotescommander"
    static let scheme = "remotescommander"
    /// The large widget shows this many.
    static let most = 8

    /// nil where the build has no shared folder (built as a Swift package, without the widget).
    private static var file: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)?.appendingPathComponent("widget.json")
    }

    static func read() -> WidgetData {
        guard let file, let d = try? Data(contentsOf: file) else { return WidgetData() }
        return (try? JSONDecoder().decode(WidgetData.self, from: d)) ?? WidgetData()
    }

    /// Writes it if it changed; true if it did.
    @discardableResult
    func write() -> Bool {
        guard let file = Self.file, self != Self.read(), let d = try? JSONEncoder().encode(self) else { return false }
        return (try? d.write(to: file, options: .atomic)) != nil
    }

    func link(_ h: WidgetHost) -> URL? {
        URL(string: "\(Self.scheme)://open/\(h.id)?t=\(token)")
    }

    /// The host a widget's link stands for; nil if it isn't one of ours.
    func host(from url: URL) -> UInt64? {
        guard url.scheme?.lowercased() == Self.scheme, url.host() == "open", !token.isEmpty,
              let c = URLComponents(url: url, resolvingAgainstBaseURL: false),
              c.queryItems?.first(where: { $0.name == "t" })?.value == token else { return nil }
        return UInt64(url.lastPathComponent)
    }
}
