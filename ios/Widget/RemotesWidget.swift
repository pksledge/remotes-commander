import AppIntents
import SwiftUI
import WidgetKit

// The home screen widget: the favourites as tiles. A tap opens the app, which – once it is
// unlocked – wakes the machine if it sleeps and opens the connection. The widget itself
// connects nowhere and knows only names, pictures and colours (WidgetData.swift).

@main
struct RemotesWidgets: WidgetBundle {
    var body: some Widget {
        FavouritesWidget()
        OneHostWidget()
    }
}

/// The app's colours (HausBausteine.swift, Theme.hostColors).
enum Farben {
    static let grund = Color(red: 0x06 / 255, green: 0x0a / 255, blue: 0x0e / 255)
    static let karte = Color(red: 0x0c / 255, green: 0x11 / 255, blue: 0x17 / 255)
    static let linie = Color(red: 0x21 / 255, green: 0x27 / 255, blue: 0x2e / 255)
    static let text = Color(red: 0xe3 / 255, green: 0xe9 / 255, blue: 0xed / 255)
    static let leise = Color(red: 0x9a / 255, green: 0xa6 / 255, blue: 0xaf / 255)
    static let gelb = Color(red: 0xf0 / 255, green: 0xb4 / 255, blue: 0x3c / 255)
    static let hosts: [UInt32] = [0x4ff890, 0x00b4bb, 0xd6a62e, 0x0f92f7, 0xed7477, 0xb88cf7, 0xf59a4a, 0x8e98f8]

    static func host(_ i: Int) -> Color {
        let v = hosts[((i % hosts.count) + hosts.count) % hosts.count]
        return Color(red: Double(v >> 16 & 0xff) / 255, green: Double(v >> 8 & 0xff) / 255, blue: Double(v & 0xff) / 255)
    }
}

struct FavouritesEntry: TimelineEntry {
    let date: Date
    let data: WidgetData
}

/// Examples for the gallery and while nothing is known yet.
private let example = WidgetData(token: "", hosts: [
    WidgetHost(id: 1, name: "Server", symbol: "server.rack", color: 0, wakes: false),
    WidgetHost(id: 2, name: "Office PC", symbol: "pc", color: 3, wakes: true),
    WidgetHost(id: 3, name: "NAS", symbol: "externaldrive", color: 2, wakes: false),
    WidgetHost(id: 4, name: "Raspberry Pi", symbol: "server.rack", color: 4, wakes: false),
], favourites: true)

struct FavouritesProvider: TimelineProvider {
    func placeholder(in context: Context) -> FavouritesEntry { FavouritesEntry(date: .now, data: example) }

    func getSnapshot(in context: Context, completion: @escaping (FavouritesEntry) -> Void) {
        let d = WidgetData.read()
        completion(FavouritesEntry(date: .now, data: context.isPreview && d.hosts.isEmpty ? example : d))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<FavouritesEntry>) -> Void) {
        // The app says when something changed.
        completion(Timeline(entries: [FavouritesEntry(date: .now, data: .read())], policy: .never))
    }
}

struct FavouritesWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "favoriten", provider: FavouritesProvider()) { e in
            FavouritesView(data: e.data).containerBackground(Farben.grund, for: .widget)
        }
        .configurationDisplayName("Favorites")
        .description("Your favorite computers: one tap wakes and connects.")
        .supportedFamilies([.systemMedium, .systemLarge])
    }
}

struct FavouritesView: View {
    @Environment(\.widgetFamily) private var family
    let data: WidgetData

    var body: some View {
        let hosts = Array(data.hosts.prefix(family == .systemLarge ? 8 : 4))
        if hosts.isEmpty {
            Text("Mark hosts as favorites in the app; they appear here.").font(.footnote).foregroundStyle(Farben.leise).multilineTextAlignment(.center)
        } else {
            let rows = stride(from: 0, to: hosts.count, by: 2).map { Array(hosts[$0..<min($0 + 2, hosts.count)]) }
            VStack(spacing: 8) {
                ForEach(rows, id: \.first?.id) { row in
                    HStack(spacing: 8) {
                        ForEach(row) { h in
                            if let url = data.link(h) {
                                Link(destination: url) { Tile(host: h) }
                            } else {
                                Tile(host: h)
                            }
                        }
                        if row.count == 1 { Color.clear }
                    }
                }
                // Tiles keep their height when there are few favourites.
                ForEach(rows.count..<max(rows.count, family == .systemLarge ? 4 : 2), id: \.self) { _ in Color.clear }
            }
        }
    }
}

struct Tile: View {
    let host: WidgetHost

    var body: some View {
        HStack(spacing: 9) {
            Image(systemName: host.symbol)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(Farben.host(host.color))
                .frame(width: 32, height: 32)
                .background(Farben.host(host.color).opacity(0.16), in: RoundedRectangle(cornerRadius: 8))
            Text(host.name).font(.subheadline.weight(.semibold)).foregroundStyle(Farben.text).lineLimit(2).minimumScaleFactor(0.85)
            Spacer(minLength: 0)
            if host.wakes {
                Image(systemName: "bolt.fill").font(.caption2).foregroundStyle(Farben.gelb).accessibilityHidden(true)
            }
        }
        .padding(.horizontal, 9)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            RoundedRectangle(cornerRadius: 12).fill(Farben.karte).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Farben.linie))
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: One computer

struct WidgetHostEntity: AppEntity {
    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Computer")
    static let defaultQuery = WidgetHostQuery()
    let id: String
    let name: String
    var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(name)") }
}

struct WidgetHostQuery: EntityQuery {
    private var all: [WidgetHostEntity] { WidgetData.read().hosts.map { WidgetHostEntity(id: String($0.id), name: $0.name) } }
    func entities(for identifiers: [String]) async -> [WidgetHostEntity] { all.filter { identifiers.contains($0.id) } }
    func suggestedEntities() async -> [WidgetHostEntity] { all }
    func defaultResult() async -> WidgetHostEntity? { all.first }
}

struct ChooseHost: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Computer"
    @Parameter(title: "Computer") var host: WidgetHostEntity?
}

struct OneHostEntry: TimelineEntry {
    let date: Date
    let host: WidgetHost?
    let link: URL?
}

struct OneHostProvider: AppIntentTimelineProvider {
    private func entry(_ c: ChooseHost, preview: Bool) -> OneHostEntry {
        var d = WidgetData.read()
        if preview, d.hosts.isEmpty { d = example }
        let h = d.hosts.first { String($0.id) == c.host?.id } ?? (c.host == nil ? d.hosts.first : nil)
        return OneHostEntry(date: .now, host: h, link: h.flatMap(d.link))
    }

    func placeholder(in context: Context) -> OneHostEntry { OneHostEntry(date: .now, host: example.hosts[1], link: nil) }
    func snapshot(for c: ChooseHost, in context: Context) async -> OneHostEntry { entry(c, preview: context.isPreview) }
    func timeline(for c: ChooseHost, in context: Context) async -> Timeline<OneHostEntry> { Timeline(entries: [entry(c, preview: false)], policy: .never) }
}

struct OneHostWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: "rechner", intent: ChooseHost.self, provider: OneHostProvider()) { e in
            OneHostView(entry: e).containerBackground(Farben.grund, for: .widget)
        }
        .configurationDisplayName("One computer")
        .description("One tap wakes and connects. Also for the lock screen.")
        .supportedFamilies([.systemSmall, .accessoryCircular, .accessoryRectangular])
    }
}

struct OneHostView: View {
    @Environment(\.widgetFamily) private var family
    let entry: OneHostEntry

    var body: some View {
        Group {
            if let h = entry.host {
                switch family {
                case .accessoryCircular:
                    ZStack {
                        AccessoryWidgetBackground()
                        Image(systemName: h.wakes ? "bolt.fill" : h.symbol).font(.title2)
                    }
                case .accessoryRectangular:
                    Label { Text(h.name).font(.headline).lineLimit(2) } icon: { Image(systemName: h.symbol) }
                        .frame(maxWidth: .infinity, alignment: .leading)
                default:
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(alignment: .top) {
                            Image(systemName: h.symbol)
                                .font(.system(size: 20, weight: .medium))
                                .foregroundStyle(Farben.host(h.color))
                                .frame(width: 44, height: 44)
                                .background(Farben.host(h.color).opacity(0.16), in: RoundedRectangle(cornerRadius: 11))
                            Spacer()
                            if h.wakes { Image(systemName: "bolt.fill").font(.footnote).foregroundStyle(Farben.gelb).accessibilityHidden(true) }
                        }
                        Spacer()
                        Text(h.name).font(.headline).foregroundStyle(Farben.text).lineLimit(2)
                        Text(h.wakes ? "Wake and connect" : "Connect").font(.caption).foregroundStyle(Farben.leise)
                    }
                }
            } else {
                Text("Choose a computer").font(.footnote).foregroundStyle(Farben.leise).multilineTextAlignment(.center)
            }
        }
        .widgetURL(entry.link)
    }
}
