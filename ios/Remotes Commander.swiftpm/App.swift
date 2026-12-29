import SwiftUI

@main
struct RemotesCommanderApp: App {
    @StateObject private var app: AppState
    @StateObject private var sync: SyncEngine
    @StateObject private var lock = AppLock()
    @State private var cover = LockCover()
    /// Asks about new servers (HostKeyQuestion.swift).
    @State private var servers = HostKeyWindow()
    @Environment(\.scenePhase) private var phase

    /// A widget or a shortcut asked for a connection: only once the app is unlocked.
    private func takeAsked() {
        guard !lock.locked, let id = app.asked else { return }
        app.asked = nil
        app.wanted = id
    }

    init() {
        let state = AppState()
        _app = StateObject(wrappedValue: state)
        _sync = StateObject(wrappedValue: SyncEngine(app: state))
    }

    var body: some Scene {
        WindowGroup {
            ZStack {
                if let trouble = app.trouble { VaultTroubleView(trouble: trouble) } else { RootView() }
                // Locked, or hidden while in the app switcher.
                if lock.locked || (lock.enabled && phase != .active) {
                    LockScreen()
                }
            }
                .environmentObject(app)
                .environmentObject(sync)
                .environmentObject(lock)
                .onChange(of: phase) { _, newPhase in
                    app.phaseChanged(newPhase)
                    defer { cover.update(lock, hidden: newPhase != .active) }
                    switch newPhase {
                    // Lock when the app goes away (the Face ID prompt itself only makes it inactive).
                    case .background: lock.lock()
                    case .inactive: break
                    case .active: if lock.locked { Task { await lock.unlock() } }
                    @unknown default: break
                    }
                }
                // The lock only covers the terminals and holds their keys back; the
                // connections and what runs in them stay as they are.
                .onChange(of: lock.locked, initial: true) { _, locked in
                    app.inputLocked = locked
                    cover.update(lock, hidden: phase != .active)
                    servers.update(locked: locked)
                    takeAsked()
                }
                .onChange(of: app.asked) { _, _ in takeAsked() }
                .onOpenURL { url in
                    // The widget: its links carry a token, others are not heard.
                    if let id = WidgetData.read().host(from: url) { app.asked = id }
                }
                .task { if lock.locked { await lock.unlock() } }
                .preferredColorScheme(.dark)
                .tint(Theme.accent)
        }
    }
}

enum Theme {
    // The names the older screens use; the values are those of HausBausteine.swift.
    static let accent = Haus.mint
    static let background = Haus.grund
    static let surface = Haus.karte
    static let line = Haus.linie
    static let dim = Haus.sehrLeise
    static let terminal = Color(red: 0x04 / 255, green: 0x07 / 255, blue: 0x0a / 255)
    static let danger = Haus.rot
    static let warn = Haus.gelb
    /// The colours a host can be given. The numbers are shared with the other apps.
    static let hostColors: [Color] = [
        Color(red: 0x4f / 255, green: 0xf8 / 255, blue: 0x90 / 255),
        Color(red: 0x00 / 255, green: 0xb4 / 255, blue: 0xbb / 255),
        Color(red: 0xd6 / 255, green: 0xa6 / 255, blue: 0x2e / 255),
        Color(red: 0x0f / 255, green: 0x92 / 255, blue: 0xf7 / 255),
        Color(red: 0xed / 255, green: 0x74 / 255, blue: 0x77 / 255),
        Color(red: 0xb8 / 255, green: 0x8c / 255, blue: 0xf7 / 255),
        Color(red: 0xf5 / 255, green: 0x9a / 255, blue: 0x4a / 255),
        Color(red: 0x8e / 255, green: 0x98 / 255, blue: 0xf8 / 255),
    ]

    static func hostColor(_ i: Int) -> Color {
        hostColors[((i % hostColors.count) + hostColors.count) % hostColors.count]
    }
}

/// iPhone: tab bar at the bottom. iPad: a sidebar on the left, like on the PC.
struct RootView: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    /// Kept here so that a change of language, which builds everything anew, stays put.
    @State private var section: AppSection? = AppSection.start
    @AppStorage(Language.key) private var language = ""
    @EnvironmentObject private var app: AppState

    var body: some View {
        Group {
            if sizeClass == .regular {
                SidebarRoot(selection: $section)
            } else {
                TabRoot(tab: Binding(get: { section ?? .hosts }, set: { section = $0 }))
            }
        }
        .onChange(of: app.wanted) { _, id in if id != nil { section = .hosts } }
        .environment(\.locale, Language.locale)
        .id(language)
    }
}

enum AppSection: String, CaseIterable, Identifiable {
    case hosts, snippets, keys, data, history, settings

    var id: String { rawValue }

    var title: String {
        switch self {
        case .hosts: return "Hosts"
        case .snippets: return "Snippets"
        case .keys: return tr("Schlüssel", "Keys")
        case .data: return "Sync"
        case .history: return tr("Verlauf", "History")
        case .settings: return tr("Einstellungen", "Settings")
        }
    }

    var icon: String {
        switch self {
        case .hosts: return "server.rack"
        case .snippets: return "terminal"
        case .keys: return "key"
        case .data: return "arrow.up.arrow.down.square"
        case .history: return "clock"
        case .settings: return "gearshape"
        }
    }

    @ViewBuilder
    var screen: some View {
        switch self {
        case .hosts: HostsView()
        case .snippets: SnippetsView()
        case .keys: KeysView()
        case .data: ImportExportView()
        case .history: HistoryView()
        case .settings: SettingsView()
        }
    }
}

struct TabRoot: View {
    @Binding var tab: AppSection

    /// Five, as many as the bar shows: a sixth would hide two of them behind the system's
    /// "Mehr". The history is the first line of the settings here.
    private static let tabs: [AppSection] = [.hosts, .snippets, .keys, .data, .settings]

    var body: some View {
        TabView(selection: Binding(get: { tab == .history ? .settings : tab }, set: { tab = $0 })) {
            ForEach(Self.tabs) { s in
                Group {
                    if s == .settings { SettingsView(history: tab == .history) } else { s.screen }
                }
                .tabItem { Label(s.title, systemImage: s.icon) }.tag(s)
            }
        }
    }
}

extension AppSection {
    /// The section shown first: the host list. In the simulator "--reiter <name>"
    /// (hosts, snippets, keys, data, history, settings) starts on another, for pictures.
    static var start: AppSection {
        #if targetEnvironment(simulator)
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "--reiter"), args.indices.contains(i + 1), let s = AppSection(rawValue: args[i + 1]) {
            return s
        }
        #endif
        return .hosts
    }
}

struct SidebarRoot: View {
    @EnvironmentObject var app: AppState
    @EnvironmentObject var sync: SyncEngine
    @Binding var selection: AppSection?

    var body: some View {
        NavigationSplitView {
            List(selection: $selection) {
                ForEach(AppSection.allCases) { s in
                    let on = (selection ?? .hosts) == s
                    NavigationLink(value: s) {
                        Label {
                            Text(s.title).fontWeight(on ? .semibold : .regular)
                        } icon: {
                            Image(systemName: s.icon).foregroundStyle(on ? Haus.mint : Haus.leise)
                        }
                        .foregroundStyle(on ? Haus.mint : Haus.text)
                        .frame(minHeight: 32)
                    }
                    .badge(badge(s))
                    .listRowBackground(
                        RoundedRectangle(cornerRadius: 10).fill(on ? Haus.mintFlaeche : .clear)
                            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(on ? Haus.mintLinie : .clear))
                    )
                }
            }
            .scrollContentBackground(.hidden)
            .background(Haus.karte.ignoresSafeArea())
            .navigationTitle("Remotes! Commander")
            .safeAreaInset(edge: .bottom) {
                Button { selection = .data } label: {
                    HStack(spacing: 9) {
                        if sync.running { ProgressView().controlSize(.small) } else { HausForm(sync.lage.zustand).font(.footnote) }
                        Text(sync.lage.kurz).font(.footnote).foregroundStyle(Haus.leise).multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 20).frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(.bottom, 4)
            }
        } detail: {
            (selection ?? .hosts).screen
                .id(selection)
        }
        .navigationSplitViewStyle(.balanced)
    }

    private func badge(_ s: AppSection) -> Int {
        switch s {
        case .hosts: return app.vault.hosts.count
        case .snippets: return app.vault.snippets.count + Library.entries.count
        case .keys: return app.keys.count
        default: return 0
        }
    }
}

extension SyncEngine {
    /// How the sync stands: a state, a word or two, and a sentence with the details.
    var lage: (zustand: HausZustand, kurz: String, satz: String, zeile: String?) {
        let last = lastSync > 0 ? tr("Zuletzt abgeglichen \(ago(lastSync))", "Last synced \(ago(lastSync))") : nil
        if !config.enabled {
            return (.grau, tr("Kein Abgleich eingerichtet", "Sync is not set up"), tr("Der Abgleich ist nicht eingerichtet", "Sync is not set up"),
                    tr("Alles bleibt auf diesem Gerät.", "Everything stays on this device."))
        }
        if offline { return (.gelb, "Offline", tr("Der Sync-Server ist nicht erreichbar", "The sync server cannot be reached"), last) }
        if isError { return (.gelb, tr("Abgleich braucht Sie", "Sync needs you"), tr("Der Abgleich ist nicht durchgelaufen", "The sync did not go through"), last) }
        if running { return (.grau, tr("Gleicht ab …", "Syncing …"), tr("Gleicht gerade ab …", "Syncing right now …"), last) }
        if lastSync == 0 { return (.grau, tr("Noch nicht abgeglichen", "Not synced yet"), tr("Noch nicht abgeglichen", "Not synced yet"), nil) }
        return (.gruen, tr("Abgeglichen \(ago(lastSync))", "Synced \(ago(lastSync))"), tr("Alles abgeglichen", "Everything is in sync"), last)
    }
}
