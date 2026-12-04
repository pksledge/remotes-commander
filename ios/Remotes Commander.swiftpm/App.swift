import SwiftUI

@main
struct RemotesCommanderApp: App {
    @StateObject private var app: AppState
    @StateObject private var sync: SyncEngine
    @StateObject private var lock = AppLock()
    @Environment(\.scenePhase) private var phase

    init() {
        let state = AppState()
        _app = StateObject(wrappedValue: state)
        _sync = StateObject(wrappedValue: SyncEngine(app: state))
    }

    var body: some Scene {
        WindowGroup {
            ZStack {
                RootView()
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
                }
                .task { if lock.locked { await lock.unlock() } }
                .preferredColorScheme(.dark)
                .tint(Theme.accent)
        }
    }
}

enum Theme {
    // "Terminal Mint", the same colours as on the PC.
    static let accent = Color(red: 0x4f / 255, green: 0xf8 / 255, blue: 0x90 / 255)
    static let accentSurface = Color(red: 0x0f / 255, green: 0x25 / 255, blue: 0x16 / 255)
    static let background = Color(red: 0x06 / 255, green: 0x0a / 255, blue: 0x0e / 255)
    static let surface = Color(red: 0x0c / 255, green: 0x11 / 255, blue: 0x17 / 255)
    static let line = Color(red: 0x21 / 255, green: 0x27 / 255, blue: 0x2e / 255)
    static let dim = Color(red: 0x88 / 255, green: 0x94 / 255, blue: 0x9d / 255)
    static let terminal = Color(red: 0x04 / 255, green: 0x07 / 255, blue: 0x0a / 255)
    static let danger = Color(red: 0xf8 / 255, green: 0x4b / 255, blue: 0x4b / 255)
    static let warn = Color(red: 0xd6 / 255, green: 0xa6 / 255, blue: 0x2e / 255)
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

    var body: some View {
        if sizeClass == .regular {
            SidebarRoot()
        } else {
            TabRoot()
        }
    }
}

enum AppSection: String, CaseIterable, Identifiable {
    case hosts, snippets, keys, data, history, settings

    var id: String { rawValue }

    var title: String {
        switch self {
        case .hosts: return "Hosts"
        case .snippets: return "Snippets"
        case .keys: return "Schlüssel"
        case .data: return "Sync"
        case .history: return "Verlauf"
        case .settings: return "Einstellungen"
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
    @State private var tab: AppSection = AppSection.start

    var body: some View {
        TabView(selection: $tab) {
            ForEach(AppSection.allCases) { s in
                s.screen.tabItem { Label(s.title, systemImage: s.icon) }.tag(s)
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
    @State private var selection: AppSection? = AppSection.start

    var body: some View {
        NavigationSplitView {
            List(selection: $selection) {
                ForEach(AppSection.allCases) { s in
                    NavigationLink(value: s) {
                        Label(s.title, systemImage: s.icon)
                    }
                    .badge(badge(s))
                }
            }
            .navigationTitle("Remotes! Commander")
            .safeAreaInset(edge: .bottom) {
                if sync.config.enabled {
                    HStack(spacing: 6) {
                        Circle().fill(sync.isError ? Theme.warn : Theme.accent).frame(width: 8, height: 8)
                        Text(sync.running ? "Synchronisiere …" : (sync.offline ? "Offline" : "Synchronisiert"))
                            .font(.caption).foregroundStyle(.secondary)
                        Spacer()
                    }
                    .padding(.horizontal).padding(.bottom, 8)
                }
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
