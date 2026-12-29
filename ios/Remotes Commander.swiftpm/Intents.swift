import AppIntents
import SwiftUI
import WidgetKit

// Shortcuts and Siri: wake a machine, put it to sleep, open a connection. The device has to
// be unlocked for each of them; opening a connection also asks for the app's own lock,
// because it shows what is on the machine. Titles are English here and translated in
// de.lproj (Localizable.strings, AppShortcuts.strings): the system reads them, not `tr`.

/// A host, as Shortcuts and Siri know it.
struct HostEntity: AppEntity {
    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Computer")
    static let defaultQuery = HostQuery()

    let id: String
    let name: String
    let symbol: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)", image: .init(systemName: symbol))
    }

    init(_ h: Host) {
        id = String(h.id)
        name = h.displayName
        symbol = h.kindSymbol
    }
}

struct HostQuery: EntityStringQuery {
    @MainActor func hosts() -> [Host] {
        AppState.current?.vault.hosts.sorted { a, b in
            a.favorite != b.favorite ? a.favorite : a.displayName.localizedCaseInsensitiveCompare(b.displayName) == .orderedAscending
        } ?? []
    }

    func entities(for identifiers: [String]) async -> [HostEntity] {
        await hosts().filter { identifiers.contains(String($0.id)) }.map(HostEntity.init)
    }

    func entities(matching string: String) async -> [HostEntity] {
        await hosts().filter { $0.displayName.localizedCaseInsensitiveContains(string) }.map(HostEntity.init)
    }

    func suggestedEntities() async -> [HostEntity] { await hosts().map(HostEntity.init) }
}

/// Offered for waking: only what can be woken.
struct WakeableHosts: DynamicOptionsProvider {
    func results() async -> [HostEntity] {
        await HostQuery().hosts().filter { WakePlan.macHex($0.mac) != nil }.map(HostEntity.init)
    }
}

/// Offered for putting to sleep: only what has a command for it.
struct SleepableHosts: DynamicOptionsProvider {
    func results() async -> [HostEntity] {
        await HostQuery().hosts().filter { Sleeper.can($0) }.map(HostEntity.init)
    }
}

/// Something went wrong, in words Siri can say.
struct IntentTrouble: Error, CustomLocalizedStringResourceConvertible {
    let text: String
    var localizedStringResource: LocalizedStringResource { "\(text)" }
}

extension HostEntity {
    /// The host itself, from the app's own data.
    @MainActor func resolve() throws -> (Host, AppState) {
        guard let app = AppState.current, !app.unreadable else {
            throw IntentTrouble(text: tr("Das Gerät ist gesperrt.", "The device is locked."))
        }
        guard let n = UInt64(id), let h = app.vault.host(n) else {
            throw IntentTrouble(text: tr("„\(name)“ gibt es nicht mehr.", "“\(name)” no longer exists."))
        }
        return (h, app)
    }
}

struct WakeIntent: AppIntent {
    static let title: LocalizedStringResource = "Wake computer"
    static let description = IntentDescription("Wakes a computer over the network, the way it is set up in the app.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @Parameter(title: "Computer", optionsProvider: WakeableHosts()) var host: HostEntity

    static var parameterSummary: some ParameterSummary { Summary("Wake \(\.$host)") }

    init() {}

    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        let (h, app) = try host.resolve()
        app.vault.log(h.displayName, h.mac, tr("Aufwecken (Kurzbefehl)", "Wake (shortcut)"))
        app.save()
        let (sent, said) = await WakeRelay.wakeQuietly(h, app: app)
        guard sent else { throw IntentTrouble(text: said) }
        return .result(dialog: "\(tr("\(h.displayName) wird geweckt. Das dauert meist 10 bis 30 Sekunden.", "Waking \(h.displayName). This usually takes 10 to 30 seconds."))")
    }
}

struct SleepIntent: AppIntent {
    static let title: LocalizedStringResource = "Put computer to sleep"
    static let description = IntentDescription("Runs the command the computer goes to sleep with. Asks first.")
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @Parameter(title: "Computer", optionsProvider: SleepableHosts()) var host: HostEntity

    static var parameterSummary: some ParameterSummary { Summary("Put \(\.$host) to sleep") }

    init() {}

    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        let (h, app) = try host.resolve()
        guard Sleeper.can(h) else {
            throw IntentTrouble(text: tr("Für \(h.displayName) ist kein Befehl zum Schlafenlegen eingetragen.", "No sleep command is set for \(h.displayName)."))
        }
        try await requestConfirmation(dialog: "\(tr("\(h.displayName) schlafen legen? Offene Verbindungen dorthin brechen ab.", "Put \(h.displayName) to sleep? Open connections to it break off."))")
        if let why = await Sleeper.send(h, app: app) { throw IntentTrouble(text: why) }
        return .result(dialog: "\(tr("\(h.displayName) geht schlafen.", "\(h.displayName) is going to sleep."))")
    }
}

struct ConnectIntent: AppIntent {
    static let title: LocalizedStringResource = "Connect to computer"
    static let description = IntentDescription("Opens the app and connects; a sleeping computer is woken first.")
    static let openAppWhenRun = true

    @Parameter(title: "Computer") var host: HostEntity

    static var parameterSummary: some ParameterSummary { Summary("Connect to \(\.$host)") }

    init() {}

    @MainActor func perform() async throws -> some IntentResult {
        let (h, app) = try host.resolve()
        app.wanted = h.id
        return .result()
    }
}

struct RemotesShortcuts: AppShortcutsProvider {
    static let shortcutTileColor: ShortcutTileColor = .teal

    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: WakeIntent(), phrases: [
            "Wake \(\.$host) with \(.applicationName)",
            "Wake up \(\.$host) with \(.applicationName)",
            "Wake a computer with \(.applicationName)",
        ], shortTitle: "Wake", systemImageName: "power")
        AppShortcut(intent: ConnectIntent(), phrases: [
            "Connect to \(\.$host) with \(.applicationName)",
            "Open \(\.$host) in \(.applicationName)",
            "Connect with \(.applicationName)",
        ], shortTitle: "Connect", systemImageName: "bolt")
        AppShortcut(intent: SleepIntent(), phrases: [
            "Put \(\.$host) to sleep with \(.applicationName)",
            "Put a computer to sleep with \(.applicationName)",
        ], shortTitle: "Sleep", systemImageName: "moon")
    }
}

extension AppState {
    /// Tells the widget and Siri about the hosts as they are now.
    func tellOutside() {
        guard !unreadable else { return }
        let old = WidgetData.read()
        var d = WidgetData(token: old.token.isEmpty ? UUID().uuidString : old.token)
        let favourites = vault.hosts.filter(\.favorite)
        d.favourites = !favourites.isEmpty
        let shown = favourites.isEmpty ? vault.hosts : favourites
        d.hosts = shown.filter { $0.firstWay != nil }.prefix(WidgetData.most).map {
            WidgetHost(id: $0.id, name: $0.displayName, symbol: $0.kindSymbol, color: $0.color, wakes: WakePlan.macHex($0.mac) != nil)
        }
        if d.write() { WidgetCenter.shared.reloadAllTimelines() }
        let names = vault.hosts.map { "\($0.id) \($0.displayName)" }
        if names != toldNames {
            toldNames = names
            RemotesShortcuts.updateAppShortcutParameters()
        }
    }
}

/// Says something over whatever is on the screen.
@MainActor
enum TopNote {
    static var top: UIViewController? {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
        // The app's own window, not the one of the lock screen (LockCover).
        var c = scene?.windows.first { $0.windowLevel == .normal && !$0.isHidden }?.rootViewController
        while let next = c?.presentedViewController, !next.isBeingDismissed { c = next }
        return c
    }

    /// The same once nothing is opening or closing any more: a question shown over a screen
    /// that is just opening gets stuck half way and hears no tap.
    @MainActor static func settledTop() async -> UIViewController? {
        for _ in 0..<50 {
            guard let c = top else { return nil }
            if !c.isBeingPresented, !c.isBeingDismissed, c.transitionCoordinator == nil { return c }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return top
    }

    /// A sheet, a remote screen or a question is open: another one can't be shown over it.
    static var covered: Bool { top?.presentingViewController != nil }

    static func show(_ title: String, _ text: String) {
        let a = UIAlertController(title: title, message: text, preferredStyle: .alert)
        a.addAction(UIAlertAction(title: "OK", style: .default))
        top?.present(a, animated: true)
    }

    /// The same, and goes on once it was read.
    static func tell(_ title: String, _ text: String) async {
        guard let top else { return }
        await withCheckedContinuation { done in
            let a = UIAlertController(title: title, message: text, preferredStyle: .alert)
            a.addAction(UIAlertAction(title: "OK", style: .default) { _ in done.resume() })
            top.present(a, animated: true)
        }
    }
}
