import SwiftUI

// Workspaces: two connections side by side under one name ("Server 1 · Proxmox" –
// the host's terminal on the left, its web page on the right). They are the same
// ones as in the Windows/Mac app and travel with the sync (schema 6).
//
// Inside a workspace this app shows what it can show itself: SSH, web pages, VNC,
// Remote Desktop and RustDesk. TeamViewer belongs to another app on the iPhone and
// iPad; such a side says so and offers to open that app.

extension Workspace: Identifiable {}

extension WorkspacePane {
    /// The kinds this app shows inside a workspace.
    static let embeddable: [Way] = [.ssh, .web, .vnc, .rdp, .rustdesk]

    /// What this side shows, worked out from the hosts as they are now.
    func content(in hosts: [Host]) -> PaneContent {
        guard let h = hosts.first(where: { $0.id == hostId }) else {
            return .missing(tr("Der Host dieser Seite wurde gelöscht.", "The host of this side was deleted."))
        }
        guard let way = Way(rawValue: kind) else {
            return .missing(tr("Die Verbindungsart „\(kind)“ zu \(h.displayName) gibt es nur am PC und am Mac.", "The connection type “\(kind)” to \(h.displayName) is only available on PC and Mac."))
        }
        guard h.has(way) else {
            return .missing(tr("\(way.name) ist für \(h.displayName) nicht mehr eingerichtet.", "\(way.name) is no longer set up for \(h.displayName)."))
        }
        switch way {
        case .ssh:
            return .terminal(h)
        case .web:
            // Never another page in its place: the side says what is wrong, and
            // "Bearbeiten" asks which page it should be.
            switch webPage(in: h) {
            case .found(let i):
                return .web(h, h.web[i])
            case .gone:
                return .missing(tr("Die Webseite „\(webHint)“ gibt es bei \(h.displayName) nicht mehr. Wählen Sie unter „Bearbeiten“ eine andere.", "The web page “\(webHint)” no longer exists for \(h.displayName). Choose another one under “Edit”."))
            case .unclear:
                return .missing(tr("„\(webHint)“ passt auf mehrere Webseiten von \(h.displayName). Wählen Sie unter „Bearbeiten“ die richtige.", "“\(webHint)” matches several web pages of \(h.displayName). Choose the right one under “Edit”."))
            }
        case .vnc:
            return .vnc(h)
        case .rdp:
            return .rdp(h)
        case .rustdesk:
            return .rustdesk(h)
        default:
            return .external(h, way)
        }
    }

    /// One line for lists: "Server 1 · SSH".
    func summary(in hosts: [Host]) -> String {
        let host = hosts.first(where: { $0.id == hostId })?.displayName ?? tr("gelöschter Host", "deleted host")
        let way = Way(rawValue: kind)?.name ?? kind
        if kind == Way.web.rawValue, let h = hosts.first(where: { $0.id == hostId }) {
            switch webPage(in: h) {
            case .found(let i): return "\(host) · \(h.web[i].displayName)"
            case .gone: return tr("\(host) · Webseite fehlt", "\(host) · web page missing")
            case .unclear: return tr("\(host) · Webseite nicht eindeutig", "\(host) · web page ambiguous")
            }
        }
        return "\(host) · \(way)"
    }
}

/// What one side of a workspace turns out to be.
enum PaneContent {
    case terminal(Host)
    case web(Host, WebLogin)
    case vnc(Host)
    case rdp(Host)
    case rustdesk(Host)
    /// A kind of connection another app speaks (TeamViewer).
    case external(Host, Way)
    /// Nothing to show, and why.
    case missing(String)
}

extension AppState {
    func upsert(_ workspace: Workspace) {
        var w = workspace
        if w.id == 0 { w.id = vault.newId() }
        if let i = vault.workspaces.firstIndex(where: { $0.id == w.id }) {
            vault.workspaces[i] = w
        } else {
            vault.workspaces.append(w)
        }
        save()
    }

    func deleteWorkspace(_ id: UInt64) {
        vault.workspaces.removeAll { $0.id == id }
        save()
    }
}

// MARK: In the host list

/// A workspace that is being shown.
struct WorkspaceTarget: Identifiable {
    let id = UUID()
    let workspace: Workspace
}

/// The section of the host list: the saved workspaces and the way to a new one.
struct WorkspacesSection: View {
    @EnvironmentObject var app: AppState
    @Binding var open: WorkspaceTarget?
    @Binding var editing: Workspace?
    @Binding var deleting: Workspace?

    var body: some View {
        Section {
            ForEach(app.vault.workspaces) { w in
                Button {
                    open = WorkspaceTarget(workspace: w)
                } label: {
                    WorkspaceRow(workspace: w, hosts: app.vault.hosts)
                }
                .swipeActions {
                    Button(tr("Löschen", "Delete")) { deleting = w }.tint(Theme.danger)
                    Button(tr("Bearbeiten", "Edit")) { editing = w }
                }
                .contextMenu {
                    Button(tr("Bearbeiten", "Edit"), systemImage: "pencil") { editing = w }
                    Button(tr("Löschen", "Delete"), systemImage: "trash", role: .destructive) { deleting = w }
                }
            }
            Button {
                editing = Workspace(id: 0, name: "", left: WorkspacePane(), right: WorkspacePane())
            } label: {
                Label(tr("Neuer Arbeitsbereich", "New workspace"), systemImage: "plus.rectangle.on.rectangle").foregroundStyle(Haus.mint)
            }
        } header: {
            Text(tr("Arbeitsbereiche", "Workspaces"))
        }
    }
}

struct WorkspaceRow: View {
    let workspace: Workspace
    let hosts: [Host]

    var body: some View {
        HStack(spacing: 12) {
            HausBild(symbol: "rectangle.split.2x1")
            VStack(alignment: .leading, spacing: 2) {
                Text(workspace.name.isEmpty ? tr("Arbeitsbereich", "Workspace") : workspace.name).fontWeight(.medium).foregroundStyle(Haus.text)
                Text("\(workspace.left.summary(in: hosts))   |   \(workspace.right.summary(in: hosts))")
                    .font(.footnote)
                    .foregroundStyle(Haus.leise)
                    .lineLimit(1)
            }
        }
    }
}

/// Shows, edits and deletes workspaces for the screen it is attached to.
struct WorkspacePresenter: ViewModifier {
    @EnvironmentObject var app: AppState
    @Binding var open: WorkspaceTarget?
    @Binding var editing: Workspace?
    @Binding var deleting: Workspace?

    func body(content: Content) -> some View {
        content
            .fullScreenCover(item: $open) { t in
                WorkspaceScreen(workspace: t.workspace).environmentObject(app)
            }
            .sheet(item: $editing) { w in
                WorkspaceEditor(workspace: w).environmentObject(app)
            }
            .alert(
                tr("Arbeitsbereich „\(deleting?.name ?? "")“ löschen?", "Delete workspace “\(deleting?.name ?? "")”?"),
                isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })
            ) {
                Button(tr("Löschen", "Delete"), role: .destructive) {
                    if let w = deleting { app.deleteWorkspace(w.id) }
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
            } message: {
                Text(tr("Er verschwindet auch auf den anderen Geräten. Die Hosts bleiben, wie sie sind.", "It also disappears from your other devices. The hosts stay as they are."))
            }
            .task {
                #if targetEnvironment(simulator)
                // Simulator only: the preview opens its first workspace by itself.
                let args = ProcessInfo.processInfo.arguments
                // "--bereich <n>": the n-th example workspace instead of the first.
                let pick = args.firstIndex(of: "--bereich").flatMap { args.indices.contains($0 + 1) ? Int(args[$0 + 1]) : nil } ?? 0
                if args.contains(AppState.workspacePreviewFlag), app.vault.workspaces.indices.contains(pick) {
                    let w = app.vault.workspaces[pick]
                    // On a first start the screen isn't ready to show something on top at once.
                    try? await Task.sleep(for: .milliseconds(800))
                    // "--liste" stays on the host list, "--editor" shows the editor.
                    if args.contains("--editor") {
                        editing = w
                    } else if !args.contains("--liste") && !args.contains("--pruefung") && !args.contains(AppState.sharePreviewFlag) {
                        open = WorkspaceTarget(workspace: w)
                    }
                }
                #endif
            }
    }
}

// MARK: Editing

struct WorkspaceEditor: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @State var workspace: Workspace

    private typealias Side = WritableKeyPath<Workspace, WorkspacePane>

    private var hosts: [Host] {
        app.vault.hosts.sorted { $0.displayName.localizedCaseInsensitiveCompare($1.displayName) == .orderedAscending }
    }

    var body: some View {
        NavigationStack {
            HausFormular {
                Section {
                    TextField("Name", text: $workspace.name, prompt: Text(tr("z. B. Server 1 · Proxmox", "e.g. Server 1 · Proxmox"))).beschriftet("Name")
                } footer: {
                    HausFuss(tr("Ohne Namen heißt er nach seinen beiden Seiten.", "Without a name it is called after its two sides."))
                }
                side(tr("Links (im Hochformat oben)", "Left (top in portrait)"), \.left)
                side(tr("Rechts (im Hochformat unten)", "Right (bottom in portrait)"), \.right)
                Section {
                } footer: {
                    HausFuss(tr("Nebeneinander zeigt diese App SSH, Webseiten, VNC, Remotedesktop und RustDesk. TeamViewer läuft hier in einer eigenen App; so eine Seite bietet an, die App zu öffnen. Arbeitsbereiche gelten auf allen Geräten.", "Side by side, this app shows SSH, web pages, VNC, Remote Desktop and RustDesk. TeamViewer runs in its own app here; such a side offers to open that app. Workspaces apply on all your devices."))
                }
            }
            .navigationTitle(workspace.id == 0 ? tr("Neuer Arbeitsbereich", "New workspace") : tr("Arbeitsbereich", "Workspace"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Abbrechen", "Cancel")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Sichern", "Save")) { save() }.disabled(!complete)
                }
            }
        }
    }

    private func side(_ title: String, _ key: Side) -> some View {
        let pane = workspace[keyPath: key]
        let host = app.vault.host(pane.hostId)
        return Section(title) {
            Picker("Host", selection: Binding(get: { pane.hostId }, set: { setHost(key, $0) })) {
                Text(tr("– wählen –", "– choose –")).tag(UInt64(0))
                if host == nil && pane.hostId != 0 {
                    Text(tr("– gelöschter Host –", "– deleted host –")).tag(pane.hostId)
                }
                ForEach(hosts) { h in
                    Text(h.displayName).tag(h.id)
                }
            }
            if let h = host {
                let kinds = Self.kinds(of: h, keeping: pane.kind)
                if kinds.isEmpty {
                    Text(tr("Für diesen Host ist noch keine Verbindung eingerichtet.", "No connection is set up for this host yet.")).foregroundStyle(Haus.leise)
                } else {
                    Picker(tr("Verbindung", "Connection"), selection: Binding(get: { pane.kind }, set: { setKind(key, $0) })) {
                        ForEach(kinds, id: \.self) { k in
                            Text(Self.kindName(k)).tag(k)
                        }
                    }
                }
                if pane.kind == Way.web.rawValue, !h.web.isEmpty {
                    let page = pane.webPage(in: h)
                    // What the side pointed at is gone, or no longer one page: say so
                    // and ask, instead of quietly showing another page.
                    if page == .gone {
                        Label(tr("Die Webseite „\(pane.webHint)“ gibt es bei \(h.displayName) nicht mehr. Bitte wählen Sie eine.", "The web page “\(pane.webHint)” no longer exists for \(h.displayName). Please choose one."), systemImage: "exclamationmark.triangle")
                            .font(.footnote).foregroundStyle(Theme.warn)
                    } else if page == .unclear {
                        Label(tr("„\(pane.webHint)“ passt auf mehrere Webseiten von \(h.displayName). Bitte wählen Sie die richtige.", "“\(pane.webHint)” matches several web pages of \(h.displayName). Please choose the right one."), systemImage: "exclamationmark.triangle")
                            .font(.footnote).foregroundStyle(Theme.warn)
                    }
                    if h.web.count > 1 || pane.webIndex(in: h) == nil {
                        Picker(tr("Seite", "Page"), selection: Binding(get: { pane.webIndex(in: h) ?? -1 }, set: { setPage(key, $0) })) {
                            if pane.webIndex(in: h) == nil {
                                Text(page == .unclear ? tr("– bitte wählen –", "– please choose –") : tr("– gelöschte Seite –", "– deleted page –")).tag(-1)
                            }
                            ForEach(Array(h.web.enumerated()), id: \.offset) { i, page in
                                // Two pages of one name: the address tells them apart.
                                let twice = h.web.filter { $0.displayName == page.displayName }.count > 1
                                Text(twice ? "\(page.displayName) · \(page.url)" : page.displayName).tag(i)
                            }
                        }
                    }
                }
            }
        }
    }

    /// The host's kinds of connection, as the Windows/Mac app names them; one this
    /// app doesn't know (set at the PC) stays in the list while it is selected.
    static func kinds(of h: Host, keeping current: String) -> [String] {
        var k = h.ways.map(\.rawValue)
        if !current.isEmpty && !k.contains(current) { k.append(current) }
        return k
    }

    static func kindName(_ key: String) -> String {
        guard let way = Way(rawValue: key) else { return tr("\(key) (nur am PC und Mac)", "\(key) (PC and Mac only)") }
        if way == .powershell { return tr("\(way.name) (nur am PC und Mac)", "\(way.name) (PC and Mac only)") }
        return WorkspacePane.embeddable.contains(way) ? way.name : tr("\(way.name) (öffnet eigene App)", "\(way.name) (opens its own app)")
    }

    private func setHost(_ key: Side, _ id: UInt64) {
        workspace[keyPath: key].hostId = id
        let h = app.vault.host(id)
        let ways = h?.ways ?? []
        if !ways.contains(where: { $0.rawValue == workspace[keyPath: key].kind }) {
            let first = ways.first { WorkspacePane.embeddable.contains($0) } ?? ways.first
            workspace[keyPath: key].kind = first?.rawValue ?? ""
        }
        workspace[keyPath: key].point(atWebOf: h)
    }

    private func setKind(_ key: Side, _ kind: String) {
        workspace[keyPath: key].kind = kind
        workspace[keyPath: key].point(atWebOf: app.vault.host(workspace[keyPath: key].hostId))
    }

    private func setPage(_ key: Side, _ index: Int) {
        guard index >= 0 else { return }
        workspace[keyPath: key].point(atWebOf: app.vault.host(workspace[keyPath: key].hostId), index: index)
    }

    private var complete: Bool {
        [workspace.left, workspace.right].allSatisfy { pane in
            guard let h = app.vault.host(pane.hostId), !pane.kind.isEmpty else { return false }
            // A web side has to name one page that is there.
            return pane.kind != Way.web.rawValue || pane.webIndex(in: h) != nil
        }
    }

    private func save() {
        var w = workspace
        w.name = w.name.trimmingCharacters(in: .whitespaces)
        if w.name.isEmpty {
            w.name = "\(w.left.summary(in: app.vault.hosts)) + \(w.right.summary(in: app.vault.hosts))"
        }
        app.upsert(w)
        dismiss()
    }
}

// MARK: The two sides

/// One side as it is shown: the terminal session, page or screen behind it.
enum LivePane {
    case terminal(TerminalSession)
    case web(WebTarget)
    case vnc(VNCTarget)
    case rdp(RdpTarget)
    case rustdesk(RustDeskTarget)
    case external(Host, Way)
    case missing(String)
}

/// A workspace on the screen: its two sides, beside each other when the screen is
/// wider than high, otherwise one above the other, with a bar between to drag.
struct WorkspaceScreen: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    let workspace: Workspace
    @State private var panes: [LivePane] = []
    /// The first side's share of the room.
    @State private var share: CGFloat = 0.5
    /// The room without the on-screen keyboard taken off: it decides how the sides lie.
    @State private var room: CGSize = .zero

    private static let bar: CGFloat = 14
    private static let space = "arbeitsbereich"

    /// Beside each other only where both sides stay wide enough to work in.
    static func sideBySide(_ size: CGSize) -> Bool {
        #if targetEnvironment(simulator)
        // The simulator can't be turned from a script: this shows the wide arrangement upright.
        if ProcessInfo.processInfo.arguments.contains("--nebeneinander") { return true }
        #endif
        return size.width >= 640 && size.width > size.height
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            GeometryReader { geo in
                // Not by what the keyboard leaves: it would turn the sides whenever it shows.
                let wide = Self.sideBySide(room == .zero ? geo.size : room)
                let total = wide ? geo.size.width : geo.size.height
                let first = max(total - Self.bar, 0) * min(max(share, 0.25), 0.75)
                // One layout for both directions: turning the device moves the two
                // sides, it doesn't make them anew (a page would load again).
                let layout = wide ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
                layout {
                    pane(0).frame(width: wide ? first : nil, height: wide ? nil : first)
                    divider(wide: wide, total: total)
                    pane(1)
                }
                .coordinateSpace(name: Self.space)
            }
        }
        .background(Theme.background)
        .background(
            GeometryReader { g in
                Color.clear
                    .onAppear { room = g.size }
                    .onChange(of: g.size) { _, s in room = s }
            }
            .ignoresSafeArea(.keyboard)
        )
        .task {
            if panes.isEmpty { panes = await open() }
        }
    }

    private var header: some View {
        ZStack {
            HStack(spacing: 6) {
                Image(systemName: "rectangle.split.2x1").foregroundStyle(Haus.leise)
                Text(workspace.name.isEmpty ? tr("Arbeitsbereich", "Workspace") : workspace.name).font(.subheadline.weight(.semibold)).lineLimit(1)
            }
            .padding(.horizontal, 110)
            HStack {
                Button(tr("Schließen", "Close")) { dismiss() }.frame(minHeight: 44)
                Spacer()
            }
        }
        .padding(.horizontal, 14)
        .background(Theme.surface)
    }

    private func divider(wide: Bool, total: CGFloat) -> some View {
        ZStack {
            Theme.line
            Capsule().fill(Theme.dim).frame(width: wide ? 4 : 40, height: wide ? 40 : 4)
        }
        .frame(width: wide ? Self.bar : nil, height: wide ? nil : Self.bar)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .named(Self.space)).onChanged { g in
                let at = wide ? g.location.x : g.location.y
                share = min(max(at / max(total, 1), 0.25), 0.75)
            }
        )
        .accessibilityLabel(tr("Trennlinie – ziehen, um die Seiten zu verändern", "Divider – drag to resize the sides"))
    }

    @ViewBuilder
    private func pane(_ i: Int) -> some View {
        Group {
            if panes.indices.contains(i) {
                switch panes[i] {
                case .terminal(let s):
                    NavigationStack { TerminalScreen(session: s) }
                case .web(let t):
                    WebScreen(target: t, embedded: true)
                case .vnc(let t):
                    VNCScreen(target: t, embedded: true)
                case .rdp(let t):
                    RdpScreen(target: t, embedded: true)
                case .rustdesk(let t):
                    RustDeskScreen(target: t, embedded: true)
                case .external(let h, let w):
                    external(h, w)
                case .missing(let why):
                    HausHinweis(zustand: .gelb, titel: tr("Diese Seite bleibt leer", "This side stays empty"), text: why)
                }
            } else {
                HausWarten(text: tr("Öffnet …", "Opening …"))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipped()
    }

    private func external(_ h: Host, _ w: Way) -> some View {
        let here = w == .powershell
            ? tr("PowerShell-Fernzugriff gibt es nur am PC und am Mac.", "PowerShell remoting is only available on PC and Mac.")
            : tr("\(w.name) läuft auf dem iPhone und iPad in einer eigenen App und lässt sich hier nicht daneben anzeigen.", "\(w.name) runs in its own app on iPhone and iPad and cannot be shown side by side here.")
        return HausHinweis(symbol: w.symbol, symbolFarbe: w.color, titel: "\(w.name) · \(h.displayName)", text: here) {
            if w != .powershell, let url = h.link(for: w, sshConfig: app.sshConfig) {
                Button(tr("\(w.name) öffnen", "Open \(w.name)")) {
                    app.noteConnection(h, target: h.address, kind: w.name)
                    openURL(url)
                }
                .buttonStyle(.haupt)
            }
        }
    }

    /// Opens both sides. A terminal that is already open for the host is shown instead
    /// of a second one (as on the PC) – unless the other side already shows it: one
    /// terminal can't be in two places.
    /// A host's second address is taken when its first one doesn't answer, as everywhere.
    private func open() async -> [LivePane] {
        var shown: Set<UUID> = []
        var out: [LivePane] = []
        for p in [workspace.left, workspace.right] {
            out.append(await open(p, shown: &shown))
        }
        return out
    }

    /// The password from Vaultwarden, if the side needs one; without it the side asks itself.
    private func withPassword(_ h: Host, _ way: Way) async -> Host {
        let (one, why) = await Tresor.shared.filled(h, way, app: app)
        if let why { await TopNote.tell(h.displayName, why) }
        return one ?? h
    }

    private func open(_ p: WorkspacePane, shown: inout Set<UUID>) async -> LivePane {
            switch p.content(in: app.vault.hosts) {
            case .terminal(let first):
                if let s = app.sessions.first(where: { $0.host.id == first.id && $0.isLive && !shown.contains($0.id) }) {
                    shown.insert(s.id)
                    return .terminal(s)
                }
                let h = await Reach.route(await withPassword(first, .ssh), kind: .ssh, sshConfig: app.sshConfig).host
                let s = app.openSession(for: h)
                shown.insert(s.id)
                return .terminal(s)
            case .web(let h, let page):
                guard !page.url.trimmingCharacters(in: .whitespaces).isEmpty else {
                    return .missing(tr("Die Adresse der Weboberfläche fehlt (Host bearbeiten › Web).", "The address of the web interface is missing (Edit host › Web)."))
                }
                app.noteConnection(h, target: page.origin, kind: "Web")
                return .web(WebTarget(title: "\(h.displayName) · \(page.displayName)", login: page))
            case .vnc(let first):
                let h = await Reach.route(await withPassword(first, .vnc), kind: .vnc, sshConfig: app.sshConfig).host
                let typed = h.address.trimmingCharacters(in: .whitespaces)
                let addr = SSHConfig.resolve(typed, in: app.sshConfig).hostName ?? typed
                guard !addr.isEmpty else { return .missing(tr("Für VNC fehlt die Adresse am Host.", "The host has no address for VNC.")) }
                app.noteConnection(h, target: addr, kind: "VNC")
                return .vnc(VNCTarget(title: "\(h.displayName) · VNC", host: addr, port: h.vncPort == 0 ? 5900 : h.vncPort,
                                      user: h.vncUser, password: h.vncPassword, viewOnly: h.vncViewOnly, clipboard: app.vault.safety.vncClipboard(for: h.vncClipboard)))
            case .rdp(let first):
                let h = await Reach.route(await withPassword(first, .rdp), kind: .rdp, sshConfig: app.sshConfig).host
                let made = RdpTarget.make(for: h, sshConfig: app.sshConfig)
                guard let t = made.target else { return .missing(made.missing ?? tr("Für Remotedesktop fehlt eine Angabe am Host.", "The host is missing details for Remote Desktop.")) }
                app.noteConnection(h, target: t.host, kind: Way.rdp.name)
                return .rdp(t)
            case .rustdesk(let h):
                let made = RustDeskTarget.make(for: h, server: app.vault.rustdeskServer, sshConfig: app.sshConfig)
                guard let t = made.target else { return .missing(made.missing ?? tr("Für RustDesk fehlt eine Angabe am Host.", "The host is missing details for RustDesk.")) }
                app.noteConnection(h, target: t.peer, kind: "RustDesk")
                return .rustdesk(t)
            case .external(let h, let w):
                return .external(h, w)
            case .missing(let why):
                return .missing(why)
            }
    }
}

// MARK: Preview in the simulator

extension AppState {
    /// Start argument that fills the simulator with example data and opens a workspace.
    static let workspacePreviewFlag = "--vorschau-arbeitsbereich"
    /// Start argument that adds a file share on a test server to the preview and opens it.
    static let sharePreviewFlag = "--vorschau-smb"

    /// The port of the preview's test server; nil outside that preview.
    static var previewSharePort: Int? {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: sharePreviewFlag), args.indices.contains(i + 2) else { return nil }
        return Int(args[i + 2])
    }
}

#if targetEnvironment(simulator)
extension AppState {
    /// A made-up backup for "--vorschau-einlesen".
    static var importPreview: BackupContents {
        var c = BackupContents()
        for (i, name) in [tr("Webserver", "Web server"), tr("Büro-PC", "Office PC"), "NAS"].enumerated() {
            var h = Host()
            h.id = UInt64(i + 1)
            h.label = name
            h.address = "192.0.2.\(80 + i)"
            c.vault.hosts.append(h)
        }
        c.vault.snippets = [Snippet(id: 9, name: tr("Dienste", "Services"), command: "systemctl --failed")]
        c.sshConfig = """
        Host web
            HostName 192.0.2.80
            User admin

        Host *
            ForwardAgent yes

        Host intern
            HostName 192.0.2.90
            ProxyCommand nc -X 5 -x 192.0.2.1:1080 %h %p
        """
        c.knownHosts = "192.0.2.80 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMSK0+B4PXfp/xKYl+enhKGjdSllcD4TmypNHXZui8w7"
        return c
    }

    /// Example data for looking at workspaces in the simulator. Not part of a build
    /// for a device. The addresses are the ones reserved for examples (192.0.2.0/24,
    /// example.org); nothing of the person's own is in here.
    func loadWorkspacePreview() {
        var v = Vault()
        var page = WebLogin()
        page.label = tr("Weboberfläche", "Web interface")
        page.url = "https://example.org/"
        // "--vorschau-web <adresse>": another page, one that brings its own certificate.
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "--vorschau-web"), args.indices.contains(i + 1) {
            page.url = args[i + 1]
            page.selfSigned = true
        }
        var wirt = Host()
        wirt.id = 1
        wirt.label = tr("Server 1 (Beispiel)", "Server 1 (example)")
        wirt.address = "192.0.2.23"
        wirt.username = "root"
        wirt.password = "beispiel"
        wirt.ssh = true
        wirt.web = [page]
        // "--vorschau-zweite <adresse> <port>": a second address, and the port both are tried on.
        if let i = args.firstIndex(of: "--vorschau-zweite"), args.indices.contains(i + 2) {
            wirt.address2 = args[i + 1]
            wirt.port = Int(args[i + 2]) ?? 22
        }
        var docker = Host()
        docker.id = 2
        docker.label = tr("Docker (Beispiel)", "Docker (example)")
        docker.address = "192.0.2.14"
        // A made-up MAC (locally administered): "Aufwecken" shows in the preview.
        docker.mac = "02:00:00:00:00:11"
        docker.username = "root"
        docker.ssh = true
        docker.rdp = true
        // RustDesk towards a server that isn't there: the side shows that it can't connect.
        docker.rustdesk = true
        docker.rustdeskId = "123456789"
        v.rustdeskServer = ["custom-rendezvous-server": "127.0.0.1:9"]
        var left = WorkspacePane()
        left.hostId = 1
        left.kind = Way.ssh.rawValue
        var right = WorkspacePane()
        right.hostId = 1
        right.kind = Way.web.rawValue
        right.point(atWebOf: wirt)
        var other = WorkspacePane()
        other.hostId = 2
        other.kind = Way.rdp.rawValue
        var desk = WorkspacePane()
        desk.hostId = 2
        desk.kind = Way.rustdesk.rawValue
        v.hosts = [wirt, docker]
        // "--vorschau-beispiele": more example machines, the same as the desktop preview,
        // for pictures of the host list (made-up names, addresses reserved for examples).
        if args.contains("--vorschau-beispiele") {
            wirt.group = tr("Rechenzentrum", "Data center"); wirt.tags = "proxmox, gpu"; wirt.favorite = true
            docker.group = tr("Rechenzentrum", "Data center"); docker.tags = "container"; docker.favorite = true
            v.hosts = [wirt, docker]
            func host(_ id: UInt64, _ label: String, _ address: String, _ user: String, _ group: String, _ tags: String, _ edit: (inout Host) -> Void = { _ in }) -> Host {
                var h = Host()
                h.id = id; h.label = label; h.address = address; h.username = user; h.group = group; h.tags = tags
                edit(&h)
                return h
            }
            v.hosts += [
                host(3, tr("Sicherung · PBS", "Backup · PBS"), "192.0.2.67", "root", tr("Rechenzentrum", "Data center"), "backup") { h in
                    var p = WebLogin(); p.label = "Proxmox Backup"; p.url = "https://192.0.2.67:8007/"; h.web = [p]; h.smb = true },
                host(4, tr("Webserver", "Web server"), "203.0.113.10", "deploy", tr("Produktion", "Production"), "web, nginx"),
                host(5, tr("Datenbank", "Database"), "203.0.113.20", "admin", tr("Produktion", "Production"), "postgres"),
                host(6, tr("Büro-PC", "Office PC"), "192.0.2.40", "user", tr("Zuhause", "Home"), "windows") { h in
                    h.kind = "windows"; h.rdp = true; h.smb = true; h.powershell = true; h.favorite = true; h.mac = "02:00:00:00:00:40"; h.sleepCommand = tr("schtasks /run /tn \"Schlafen\"", "schtasks /run /tn \"Sleep\"") },
                host(7, "Raspberry Pi", "192.0.2.30", "pi", tr("Zuhause", "Home"), "iot") { h in h.vnc = true },
                host(8, "Router", "192.0.2.1", "", tr("Zuhause", "Home"), "netz") { h in
                    h.ssh = false; var p = WebLogin(); p.label = "Router"; p.url = "https://192.0.2.1/"; h.web = [p] },
                host(9, tr("Laptop Mama", "Mom's laptop"), "192.0.2.41", "", tr("Familie", "Family"), "") { h in
                    h.ssh = false; h.rustdesk = true; h.rustdeskId = "123456789"; h.teamviewer = true; h.teamviewerId = "987654321" },
            ]
        }
        // "--vorschau-smb <host> <port> <zugangsdatei> [freigabe]": a file share on a
        // throwaway test server; user and password come from that file on the Mac.
        if let i = args.firstIndex(of: AppState.sharePreviewFlag), args.indices.contains(i + 3),
           let text = try? String(contentsOfFile: args[i + 3], encoding: .utf8) {
            let lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            var share = Host()
            share.id = 3
            share.label = tr("Freigabe (Testserver)", "Share (test server)")
            share.address = args[i + 1]
            share.smb = true
            share.smbShare = args.indices.contains(i + 4) && !args[i + 4].hasPrefix("--") ? args[i + 4] : ""
            share.windowsUser = lines.first ?? ""
            share.windowsPassword = lines.count > 1 ? lines[1] : ""
            v.hosts.append(share)
        }
        // "--vorschau-sftp <host> <port> <zugangsdatei>": the same test server over SSH
        // (SFTP), signed in with the user and password from that file.
        if let i = args.firstIndex(of: "--vorschau-sftp"), args.indices.contains(i + 3),
           let text = try? String(contentsOfFile: args[i + 3], encoding: .utf8) {
            let lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            var box = Host()
            box.id = 4
            box.label = tr("SFTP (Testserver)", "SFTP (test server)")
            box.address = args[i + 1]
            box.port = Int(args[i + 2]) ?? 22
            box.username = lines.first ?? ""
            box.password = lines.count > 1 ? lines[1] : ""
            v.hosts.append(box)
        }
        v.workspaces = [
            Workspace(id: 10, name: tr("Server 1 · Proxmox", "Server 1 · Proxmox"), left: left, right: right),
            Workspace(id: 11, name: tr("Server 1 und Docker", "Server 1 and Docker"), left: left, right: other),
            Workspace(id: 12, name: tr("Docker · Remotedesktop und RustDesk", "Docker · Remote Desktop and RustDesk"), left: other, right: desk),
        ]
        // "--vorschau-seite-fehlt": a workspace whose web page was deleted, and one saved
        // before schema 9 that fits two pages of one name – both ask in "Bearbeiten".
        if args.contains("--vorschau-seite-fehlt") {
            var second = page
            second.url = "https://example.net/"
            v.hosts[0].web.append(second)
            var gone = WorkspacePane()
            gone.hostId = 1
            gone.kind = Way.web.rawValue
            gone.webId = 4711
            gone.webLabel = "Grafana"
            gone.webUrl = "https://grafana.example/"
            var unclear = WorkspacePane()
            unclear.hostId = 1
            unclear.kind = Way.web.rawValue
            unclear.webLabel = page.label
            unclear.webUrl = "https://alt.example/"
            v.workspaces.append(Workspace(id: 13, name: tr("Server 1 · Überwachung", "Server 1 · Monitoring"), left: left, right: gone))
            v.workspaces.append(Workspace(id: 14, name: tr("Server 1 · alte Seite", "Server 1 · old page"), left: left, right: unclear))
        }
        v.numberWebPages()
        v.nextId = 20
        if args.contains("--vorschau-beispiele") {
            let t = now()
            v.history = [
                HistoryEntry(time: t - 540, hostLabel: wirt.label, target: "root@192.0.2.23", kind: "SSH"),
                HistoryEntry(time: t - 3 * 3600, hostLabel: tr("Webserver", "Web server"), target: "deploy@203.0.113.10", kind: "SSH"),
                HistoryEntry(time: t - 5 * 3600, hostLabel: wirt.label, target: "https://example.org", kind: "Web"),
                HistoryEntry(time: t - 86400, hostLabel: tr("Büro-PC", "Office PC"), target: "192.0.2.40", kind: "RDP"),
                HistoryEntry(time: t - 3 * 86400, hostLabel: tr("Datenbank", "Database"), target: "admin@203.0.113.20", kind: "SSH"),
            ]
            // The public half only: a made-up key to look at, nothing goes into the keychain.
            keys = [StoredKey(name: "demo-ed25519", privateKey: "", publicKey: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDxGSX910uvvJgc0k7eY7pGS/PlsbgOu6DbQWsoxzx+P demo@example")]
            for i in v.hosts.indices {
                if let last = v.history.first(where: { $0.hostLabel == v.hosts[i].label }) { v.hosts[i].lastConnected = last.time }
            }
        }
        vault = v
    }
}
#endif
