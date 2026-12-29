import SwiftUI

// The host page of version 2: chips on top choose what is shown (favourites, groups,
// kinds of connection), every host carries one pictogram per way to reach it, and a
// tap on the host opens everything about it.

/// The ways to reach a host, in the order their pictograms are shown.
enum Way: String, CaseIterable, Identifiable, Hashable {
    case ssh, rdp, vnc, rustdesk, teamviewer, web, powershell

    var id: String { rawValue }

    var name: String {
        switch self {
        case .ssh: return "SSH"
        case .rdp: return tr("Remotedesktop", "Remote Desktop")
        case .vnc: return "VNC"
        case .rustdesk: return "RustDesk"
        case .teamviewer: return "TeamViewer"
        case .web: return "Web"
        case .powershell: return "PowerShell"
        }
    }

    var symbol: String {
        switch self {
        case .ssh: return "terminal"
        case .rdp: return "display"
        case .vnc: return "eye"
        case .rustdesk: return "rectangle.on.rectangle"
        case .teamviewer: return "arrow.left.arrow.right.circle"
        case .web: return "globe"
        case .powershell: return "apple.terminal"
        }
    }

    /// One colour per kind of connection, so a pictogram is recognised before it is read.
    /// The same colours as in the desktop app (`theme::PROTO`).
    var color: Color {
        switch self {
        case .ssh: return Haus.mint
        case .rdp: return Color(red: 0x3d / 255, green: 0xa5 / 255, blue: 0xf9 / 255)
        case .vnc: return Color(red: 0xb8 / 255, green: 0x8c / 255, blue: 0xf7 / 255)
        case .rustdesk: return Color(red: 0xf5 / 255, green: 0x9a / 255, blue: 0x4a / 255)
        case .teamviewer: return Color(red: 0x1f / 255, green: 0xc8 / 255, blue: 0xd0 / 255)
        case .web: return Color(red: 0xe3 / 255, green: 0xb8 / 255, blue: 0x3c / 255)
        case .powershell: return Color(red: 0x8e / 255, green: 0x98 / 255, blue: 0xf8 / 255)
        }
    }

    /// The name `Host.remoteLinks` gives the link of this way.
    var linkName: String? {
        switch self {
        case .rdp: return tr("Remotedesktop", "Remote Desktop")
        case .rustdesk: return "RustDesk"
        case .teamviewer: return "TeamViewer"
        case .vnc: return tr("Bildschirmfreigabe (VNC)", "Screen sharing (VNC)")
        default: return nil
        }
    }
}

extension Host {
    func has(_ w: Way) -> Bool {
        switch w {
        case .ssh: return ssh
        case .rdp: return rdp
        case .vnc: return vnc
        case .rustdesk: return rustdesk
        case .teamviewer: return teamviewer
        case .web: return !web.isEmpty
        case .powershell: return powershell
        }
    }

    var ways: [Way] { Way.allCases.filter { has($0) } }
    /// What "Wecken und verbinden" opens: the screen of a Windows machine, otherwise the
    /// first kind of connection (PowerShell isn't available here).
    var firstWay: Way? { kind == "windows" && rdp ? .rdp : ways.first { $0 != .powershell } }

    /// The picture of the host's file share (which is not one of the ways).
    static let shareSymbol = "externaldrive.connected.to.line.below"
    /// Pink, as in the desktop app: a share is not one of the `Way`s, but recognised the same.
    static let shareColor = Color(red: 0xf0 / 255, green: 0x7a / 255, blue: 0xb0 / 255)

    func link(for w: Way, sshConfig: String = "") -> URL? {
        guard let n = w.linkName else { return nil }
        let links = remoteLinks(sshConfig: sshConfig)
        if let u = links.first(where: { $0.name == n })?.url { return u }
        // TeamViewer without an ID: the stored session link is the way.
        return w == .teamviewer ? links.first(where: { $0.name == Host.sessionLinkName })?.url : nil
    }

    /// The picture of the machine by its kind.
    var kindSymbol: String {
        switch kind {
        case "windows": return "pc"
        case "mac": return "laptopcomputer"
        case "router": return "wifi.router"
        case "nas": return "externaldrive"
        case "vm": return "square.on.square"
        case "cloud": return "cloud"
        default: return "server.rack"
        }
    }

    func matches(_ q: String) -> Bool {
        if q.isEmpty { return true }
        if [label, address, username, tags, group, notes, rustdeskId, teamviewerId].contains(where: { $0.lowercased().contains(q) }) { return true }
        return web.contains { $0.label.lowercased().contains(q) || $0.url.lowercased().contains(q) }
    }
}

extension Host {
    /// Where the host really is, for telling whether two entries mean the same machine:
    /// the address in small letters – and for a bare name (an SSH alias from the PC,
    /// which this device can't look up), the IP address in its tags, where there is
    /// exactly one (they carry it since 15.11.2026).
    var placeKey: String {
        let a = address.trimmingCharacters(in: .whitespaces).lowercased()
        guard !a.isEmpty, !a.contains("."), !a.contains(":") else { return a }
        let ips = tags.split(whereSeparator: { $0 == "," || $0 == " " }).map(String.init).filter(Host.isIPv4)
        return ips.count == 1 ? ips[0] : a
    }

    static func isIPv4(_ s: String) -> Bool {
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts.allSatisfy { p in !p.isEmpty && p.count <= 3 && p.allSatisfy(\.isNumber) && (Int(p) ?? 999) <= 255 }
    }

    /// The machines that are entered more than once, as the Windows/Mac app's view
    /// "Mehrfach eingetragen" shows them (model.rs `duplicate_hosts`): where they are,
    /// and the entries, in the order of the list.
    static func duplicates(_ hosts: [Host]) -> [(String, [Host])] {
        var groups: [(String, [Host])] = []
        for h in hosts {
            let key = h.placeKey
            if key.isEmpty { continue }
            if let i = groups.firstIndex(where: { $0.0 == key }) { groups[i].1.append(h) } else { groups.append((key, [h])) }
        }
        return groups.filter { $0.1.count > 1 }
    }
}

enum HostFilter: Hashable {
    case all, favorites, recent
    /// Machines entered more than once.
    case duplicates
    case group(String)
    case way(Way)

    var title: String {
        switch self {
        case .all: return tr("Alle", "All")
        case .favorites: return tr("Favoriten", "Favorites")
        case .recent: return tr("Zuletzt", "Recent")
        case .duplicates: return tr("Mehrfach eingetragen", "Entered multiple times")
        case .group(let g): return g
        case .way(let w): return w.name
        }
    }

    var symbol: String? {
        switch self {
        case .favorites: return "star.fill"
        case .duplicates: return "square.on.square"
        case .way(let w): return w.symbol
        default: return nil
        }
    }

    var symbolColor: Color? {
        if case .way(let w) = self { return w.color }
        // Gold, as on the hosts themselves.
        if case .favorites = self { return Haus.gelb }
        return nil
    }

    func keeps(_ h: Host) -> Bool {
        switch self {
        case .all: return true
        case .favorites: return h.favorite
        case .recent: return h.lastConnected > 0
        case .duplicates: return true // narrowed by the view, which knows the whole list
        case .group(let g): return h.group.trimmingCharacters(in: .whitespaces) == g
        case .way(let w): return h.has(w)
        }
    }
}

enum HostRoute: Hashable {
    case session(UUID)
    case host(UInt64)
}

struct HostsView: View {
    @EnvironmentObject var sync: SyncEngine
    @EnvironmentObject var app: AppState
    @Environment(\.openURL) private var openURL
    @State private var path: [HostRoute] = []
    @State private var search = ""
    @State private var editing: Host?
    @State private var web: WebTarget?
    @State private var vncTarget: VNCTarget?
    @State private var files: FilesTarget?
    /// The host whose TeamViewer link found no TeamViewer app: asks how to go on.
    @State private var teamviewerMissing: Host?
    @State private var workspace: WorkspaceTarget?
    /// Says that a host's second address was taken.
    @State private var routeNote: String?
    @State private var checking: Host?
    /// "Alle prüfen": the hosts the list showed when it was chosen (nil = not open).
    #if targetEnvironment(simulator)
    @State private var importPreview: ImportItem?
    #endif
    @State private var checkingAll: CheckAllTarget?
    @State private var rustdesk: RustDeskTarget?
    @State private var rdp: RdpTarget?
    @State private var editingWorkspace: Workspace?
    @State private var deletingWorkspace: Workspace?
    /// The host about to be deleted, waiting for the "yes".
    @State private var deletingHost: Host?
    @State private var filter: HostFilter = .all
    @State private var notice: String?
    /// The host "Aufwecken" was chosen for (WakeRelay.swift takes it from there).
    @State private var wakeTarget: WakeWish?
    /// The machine woken for a connection, and the one chosen to go to sleep (SSHRun.swift).
    @State private var woken: UInt64?
    @State private var toSleep: Host?

    var body: some View {
        NavigationStack(path: $path) {
            HausListe {
                HausKopf {
                    if search.isEmpty && !app.vault.hosts.isEmpty { HostsLage() }
                    HausAuswahl {
                        ForEach(filters, id: \.self) { f in
                            HausWahl(titel: f.title, symbol: f.symbol, symbolFarbe: f.symbolColor, zahl: f == .duplicates ? duplicateHosts.count : app.vault.hosts.filter { f.keeps($0) }.count, an: filter == f) { filter = f }
                        }
                    }
                }

                if !app.sessions.isEmpty {
                    Section(tr("Offene Sitzungen", "Open sessions")) {
                        ForEach(app.sessions) { s in
                            NavigationLink(value: HostRoute.session(s.id)) {
                                SessionRow(session: s)
                            }
                            .swipeActions {
                                Button(tr("Schließen", "Close"), role: .destructive) { app.closeSession(s.id) }
                            }
                        }
                    }
                }

                // Workspaces belong to the whole list, not to a search or a filter.
                if !app.vault.hosts.isEmpty && filter == .all && search.trimmingCharacters(in: .whitespaces).isEmpty {
                    WorkspacesSection(open: $workspace, editing: $editingWorkspace, deleting: $deletingWorkspace)
                }

                if app.vault.hosts.isEmpty {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(tr("Noch keine Hosts", "No hosts yet")).font(.title3.weight(.semibold))
                            Text(tr("Legen Sie einen Host an – oder richten Sie unter „Sync“ die Synchronisierung ein, dann kommen die Hosts vom PC.", "Add a host – or set up syncing under “Sync”, and the hosts come over from your PC."))
                                .foregroundStyle(Haus.leise)
                            Button(tr("Host anlegen", "Add host"), action: newHost).buttonStyle(.haupt).padding(.top, 8)
                        }
                        .padding(.vertical, 8)
                    }
                } else if groups.isEmpty {
                    Section {
                        if quickTarget != nil {
                            Button { quickConnect() } label: {
                                Label(tr("Per SSH verbinden mit \(search.trimmingCharacters(in: .whitespaces))", "Connect via SSH to \(search.trimmingCharacters(in: .whitespaces))"), systemImage: "terminal")
                            }
                        } else {
                            Text(filter == .all ? tr("Keine Treffer", "No results") : tr("Keine Treffer unter „\(filter.title)“", "No results under “\(filter.title)”")).foregroundStyle(Haus.leise)
                            if filter != .all { Button(tr("Alle Hosts zeigen", "Show all hosts")) { filter = .all } }
                        }
                    }
                }

                ForEach(groups, id: \.0) { group, hosts in
                    Section {
                        ForEach(hosts) { h in
                            HostRow(host: h, open: { way, index in open(h, way, index) }, tap: { path.append(.host(h.id)) }, wake: { wakeTarget = WakeWish(host: h) })
                                .swipeActions(edge: .leading) {
                                    Button(h.favorite ? tr("Kein Favorit", "Not a favorite") : tr("Favorit", "Favorite")) { toggleFavorite(h) }.tint(Haus.mintLinie)
                                }
                                .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                    // Asks first, so not the kind of button that makes the row vanish.
                                    Button(tr("Löschen", "Delete")) { deletingHost = h }.tint(Theme.danger)
                                    Button(tr("Bearbeiten", "Edit")) { editing = h }.tint(Haus.grau)
                                }
                                .contextMenu {
                                    ForEach(h.ways) { w in
                                        if w == .web {
                                            ForEach(Array(h.web.enumerated()), id: \.offset) { i, page in
                                                Button("Web: \(page.displayName)", systemImage: w.symbol) { open(h, .web, i) }
                                            }
                                        } else if w != .powershell {
                                            Button(tr("\(w.name) öffnen", "Open \(w.name)"), systemImage: w.symbol) { open(h, w, 0) }
                                        }
                                    }
                                    if h.ssh {
                                        Button(tr("Dateien", "Files"), systemImage: "folder") { openFiles(h, share: false) }
                                    }
                                    if h.smb {
                                        Button(tr("Dateifreigabe", "File share"), systemImage: Host.shareSymbol) { openFiles(h, share: true) }
                                    }
                                    if WakePlan.macHex(h.mac) != nil {
                                        if let way = h.firstWay {
                                            Button(tr("Wecken und verbinden", "Wake and connect"), systemImage: "bolt") { wakeTarget = WakeWish(host: h, way: way) }
                                        }
                                        Button(tr("Aufwecken (Wake-on-LAN)", "Wake (Wake-on-LAN)"), systemImage: "power") { wakeTarget = WakeWish(host: h) }
                                    }
                                    if Sleeper.can(h) {
                                        Button(tr("Schlafen legen", "Put to sleep"), systemImage: "moon") { toSleep = h }
                                    }
                                    Button(h.favorite ? tr("Aus den Favoriten nehmen", "Remove from favorites") : tr("Zu den Favoriten", "Add to favorites"), systemImage: "star") { toggleFavorite(h) }
                                    Button(tr("Bearbeiten", "Edit"), systemImage: "pencil") { editing = h }
                                    Button(tr("Duplizieren", "Duplicate"), systemImage: "plus.square.on.square") { duplicate(h) }
                                    Button(tr("Löschen …", "Delete …"), systemImage: "trash", role: .destructive) { deletingHost = h }
                                }
                        }
                    } header: {
                        if !group.isEmpty {
                            Text(group).textCase(nil)
                        }
                    }
                }
            }
            .searchable(text: $search, prompt: tr("Suchen – oder benutzer@adresse", "Search – or user@address"))
            .onSubmit(of: .search) { if groups.isEmpty { quickConnect() } }
            .navigationTitle("Hosts")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button(action: checkAll) {
                        Label(tr("Alle prüfen", "Check all"), systemImage: "stethoscope")
                    }
                    .disabled(groups.isEmpty)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button(action: newHost) {
                        Label(tr("Neuer Host", "New host"), systemImage: "plus")
                    }
                }
            }
            .sheet(item: $editing) { h in
                HostEditor(host: h)
            }
            .sheet(item: $checkingAll) { t in
                CheckAllSheet(hosts: t.hosts).environmentObject(app)
            }
            .fullScreenCover(item: $web) { t in
                WebScreen(target: t)
            }
            .fullScreenCover(item: $vncTarget) { t in
                VNCScreen(target: t)
            }
            .fullScreenCover(item: $files) { t in
                FilesScreen(target: t)
            }
            .alert(
                tr("Host „\(deletingHost?.displayName ?? "")“ löschen?", "Delete host “\(deletingHost?.displayName ?? "")”?"),
                isPresented: Binding(get: { deletingHost != nil }, set: { if !$0 { deletingHost = nil } })
            ) {
                Button(tr("Löschen", "Delete"), role: .destructive) {
                    if let h = deletingHost { app.deleteHost(h.id) }
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
            } message: {
                Text(sync.config.enabled
                    ? tr("Gelöscht werden auch die gespeicherten Kennwörter. Beim nächsten Abgleich verschwindet der Host auf Ihren anderen Geräten.", "The saved passwords are deleted too. At the next sync the host disappears from your other devices.")
                    : tr("Gelöscht werden auch die gespeicherten Kennwörter.", "The saved passwords are deleted too."))
            }
            .modifier(WorkspacePresenter(open: $workspace, editing: $editingWorkspace, deleting: $deletingWorkspace))
            .modifier(ReachPresenter(note: $routeNote, checking: $checking, rustdesk: $rustdesk, rdp: $rdp))
            .task {
                #if targetEnvironment(simulator)
                // Simulator preview: open the test server's file share by itself.
                if ProcessInfo.processInfo.arguments.contains(AppState.sharePreviewFlag), let h = app.vault.host(3) {
                    try? await Task.sleep(for: .milliseconds(800))
                    files = FilesTarget(host: h, kind: .smb)
                }
                // … and with "--vorschau-sftp" its files over SSH.
                if ProcessInfo.processInfo.arguments.contains("--vorschau-sftp"), let h = app.vault.host(4) {
                    try? await Task.sleep(for: .milliseconds(800))
                    files = FilesTarget(host: h, kind: .sftp)
                }
                // "--tresor": the sheet that opens Vaultwarden.
                if ProcessInfo.processInfo.arguments.contains("--tresor") {
                    try? await Task.sleep(for: .milliseconds(1200))
                    await Tresor.shared.unlock(for: tr("Büro-PC", "Office PC"))
                }
                // "--tresor-probe <server> <konto> <kennwort> <code> <eintrag …>": signs in to a
                // test server; what came of it goes to the console.
                let probe = Array(ProcessInfo.processInfo.arguments.drop { $0 != "--tresor-probe" }.dropFirst())
                if probe.count >= 5 { await Vaultwarden.probe(probe) }
                // "--vorschau-rustdesk <peer> <rendezvous> [key]": the RustDesk screen.
                let args = ProcessInfo.processInfo.arguments
                if let i = args.firstIndex(of: "--vorschau-rustdesk"), args.indices.contains(i + 2) {
                    try? await Task.sleep(for: .milliseconds(800))
                    var server = ["custom-rendezvous-server": args[i + 2]]
                    if args.indices.contains(i + 3), !args[i + 3].hasPrefix("--") { server["key"] = args[i + 3] }
                    rustdesk = RustDeskTarget(title: tr("Vorschau · RustDesk", "Preview · RustDesk"), peer: args[i + 1], password: "", server: server)
                }
                // "--vorschau-muster <breite> <höhe> <bilder/s>": the RustDesk screen with a moving
                // test pattern instead of a peer, to see how the display keeps up.
                if let i = args.firstIndex(of: "--vorschau-muster"), args.indices.contains(i + 3),
                   let w = Int(args[i + 1]), let h = Int(args[i + 2]), let fps = Int(args[i + 3]) {
                    try? await Task.sleep(for: .milliseconds(800))
                    rustdesk = RustDeskTarget(title: tr("Vorschau · Muster", "Preview · Pattern"), peer: "muster", password: "", server: [:], pattern: (w, h, fps))
                }
                // "--vorschau-rdp <host> <port> <user> <kennwortdatei> [gemerktes zertifikat]": the
                // Remote Desktop screen; the password comes from a file so it is in no command
                // line. The last one stands in for a certificate remembered earlier.
                if let i = args.firstIndex(of: "--vorschau-rdp"), args.indices.contains(i + 4) {
                    try? await Task.sleep(for: .milliseconds(800))
                    if args.indices.contains(i + 5), !args[i + 5].hasPrefix("--") {
                        RdpCerts.remember(args[i + 5], host: args[i + 1], port: Int(args[i + 2]) ?? 3389)
                    }
                    let secret = (try? String(contentsOfFile: args[i + 4], encoding: .utf8))?.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
                    rdp = RdpTarget(title: tr("Vorschau · Remotedesktop", "Preview · Remote Desktop"), host: args[i + 1], port: Int(args[i + 2]) ?? 3389, user: args[i + 3], password: secret, domain: "")
                }
                // "--vorschau-vnc <host> <port>": the VNC screen.
                if let i = args.firstIndex(of: "--vorschau-vnc"), args.indices.contains(i + 2) {
                    try? await Task.sleep(for: .milliseconds(800))
                    vncTarget = VNCTarget(title: tr("Vorschau · VNC", "Preview · VNC"), host: args[i + 1], port: Int(args[i + 2]) ?? 5900, user: "", password: "", viewOnly: false)
                }
                // "--host <id>": a host's page; "--host-editor <id>": its editor.
                if let i = args.firstIndex(of: "--host"), args.indices.contains(i + 1), let id = UInt64(args[i + 1]) { path.append(.host(id)) }
                if let i = args.firstIndex(of: "--host-editor"), args.indices.contains(i + 1), let id = UInt64(args[i + 1]) {
                    try? await Task.sleep(for: .milliseconds(800))
                    editing = app.vault.host(id)
                }
                // "--vorschau-fingerabdruck": the question about a server that is new (its key was
                // made for this picture and thrown away); with "andere-art" one with a new kind of key.
                if let i = args.firstIndex(of: "--vorschau-fingerabdruck") {
                    try? await Task.sleep(for: .milliseconds(800))
                    let other = args.indices.contains(i + 1) && args[i + 1] == "andere-art"
                    let q = HostKeyQuestion(pattern: "192.0.2.23", key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMSK0+B4PXfp/xKYl+enhKGjdSllcD4TmypNHXZui8w7", otherKind: other, name: app.vault.host(1)?.displayName ?? "")
                    _ = await HostKeyDesk.shared.ask(q)
                }
                // "--vorschau-einlesen": what a backup brings in, before it is taken.
                if args.contains("--vorschau-einlesen") {
                    try? await Task.sleep(for: .milliseconds(800))
                    importPreview = ImportItem(data: Data())
                }
                // "--pruefung-alle": "Alle prüfen" for the hosts of the list.
                if ProcessInfo.processInfo.arguments.contains("--pruefung-alle") {
                    try? await Task.sleep(for: .milliseconds(800))
                    checkingAll = CheckAllTarget(hosts: groups.flatMap(\.1))
                }
                // "--pruefung": "Verbindung prüfen" for the first example host.
                if ProcessInfo.processInfo.arguments.contains("--pruefung"), let h = app.vault.host(1) {
                    try? await Task.sleep(for: .milliseconds(800))
                    checking = h
                }
                #endif
            }
            #if targetEnvironment(simulator)
            .sheet(item: $importPreview) { _ in ReadBackupSheet(data: Data(), ready: AppState.importPreview) { notice = $0 } }
            #endif
            .wakeFlow($wakeTarget, then: wokeUp)
            .onChange(of: app.wanted, initial: true) { _, id in if let id { connect(id) } }
            .alert(tr("Hinweis", "Note"), isPresented: Binding(get: { notice != nil }, set: { if !$0 { notice = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(notice ?? "")
            }
            .alert(tr("TeamViewer ist auf diesem Gerät nicht installiert", "TeamViewer is not installed on this device"),
                   isPresented: Binding(get: { teamviewerMissing != nil }, set: { if !$0 { teamviewerMissing = nil } }),
                   presenting: teamviewerMissing) { h in
                if let link = Host.teamviewerSessionLink(h.teamviewerLink) {
                    Button(tr("Sitzungslink im Browser öffnen", "Open session link in the browser")) { openURL(link) }
                }
                Button(tr("TeamViewer Web öffnen", "Open TeamViewer Web")) {
                    let id = h.teamviewerId.filter { $0.isNumber }
                    if !id.isEmpty { UIPasteboard.general.string = id }
                    var page = WebLogin()
                    page.label = "TeamViewer Web"
                    page.url = "https://web.teamviewer.com"
                    let target = WebTarget(title: "\(h.displayName) · TeamViewer Web", login: page)
                    // After the alert is gone: two presentations at once would drop one.
                    DispatchQueue.main.async { web = target }
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
            } message: { h in
                Text(h.teamviewerId.filter { $0.isNumber }.isEmpty
                     ? tr("TeamViewer Web öffnet sich in der App. Dort mit dem TeamViewer-Konto anmelden.", "TeamViewer Web opens inside the app. Sign in there with your TeamViewer account.")
                     : tr("TeamViewer Web öffnet sich in der App. Dort mit dem TeamViewer-Konto anmelden; die TeamViewer-ID liegt dann in der Zwischenablage.", "TeamViewer Web opens inside the app. Sign in there with your TeamViewer account; the TeamViewer ID will be on the clipboard."))
            }
            .navigationDestination(for: HostRoute.self) { route in
                switch route {
                case .session(let id):
                    if let s = app.session(id) {
                        TerminalScreen(session: s)
                    } else {
                        Text(tr("Diese Sitzung ist geschlossen.", "This session is closed.")).foregroundStyle(Haus.leise)
                    }
                case .host(let id):
                    if let h = app.vault.host(id) {
                        HostDetail(host: h, open: { way, index in open(h, way, index) }, files: { openFiles(h, share: false) },
                                   share: { openFiles(h, share: true) }, check: { checking = h }, edit: { editing = h }, favorite: { toggleFavorite(h) }, wokeUp: wokeUp, sleep: { toSleep = h })
                    } else {
                        Text(tr("Diesen Host gibt es nicht mehr.", "This host no longer exists.")).foregroundStyle(Haus.leise)
                    }
                }
            }
        }
        .modifier(SleepFlow(woken: $woken, chosen: $toSleep, busy: busy))
    }

    /// A connection is open that may go to the machine that was woken.
    private var busy: Bool {
        web != nil || vncTarget != nil || files != nil || rustdesk != nil || rdp != nil || workspace != nil || app.sessions.contains { $0.host.id == woken }
    }

    /// A widget or a shortcut wants this host: wakes it if it sleeps, then connects the
    /// way it is mostly reached.
    private func connect(_ id: UInt64) {
        app.wanted = nil
        guard let h = app.vault.host(id) else {
            notice = tr("Diesen Host gibt es nicht mehr.", "This host no longer exists.")
            return
        }
        Task {
            // The lock screen goes and the list appears first.
            try? await Task.sleep(for: .milliseconds(400))
            if TopNote.covered {
                TopNote.show(tr("\(h.displayName) wartet", "\(h.displayName) is waiting"),
                             tr("Erst schließen, was gerade offen ist, dann noch einmal antippen.", "Close what is open first, then tap again."))
                return
            }
            path = []
            guard let way = h.firstWay else {
                path = [.host(h.id)]
                return
            }
            if WakePlan.macHex(h.mac) != nil { wakeTarget = WakeWish(host: h, way: way) } else { open(h, way, 0) }
        }
    }

    /// "Wecken und verbinden": the machine answers, now the connection.
    private func wokeUp(_ w: WakeWish, _ asleep: Bool) {
        if asleep { woken = w.host.id }
        if let way = w.way { open(w.host, way, w.index) }
    }

    private func checkAll() { checkingAll = CheckAllTarget(hosts: groups.flatMap(\.1)) }

    private func newHost() {
        var h = Host()
        h.color = Int(app.vault.nextId + 1) % Theme.hostColors.count
        if case .group(let g) = filter { h.group = g }
        h.rdpShare = app.vault.safety.rdpShareNew
        editing = h
    }

    /// The chips: the fixed ones, then every group, then every kind of connection in use.
    private var filters: [HostFilter] {
        var out: [HostFilter] = [.all, .favorites, .recent]
        out += app.vault.groups.map { .group($0) }
        out += Way.allCases.filter { w in app.vault.hosts.contains { $0.has(w) } }.map { .way($0) }
        // Only when there is something to tidy – and while it is chosen.
        if !duplicateHosts.isEmpty || filter == .duplicates { out.append(.duplicates) }
        return out
    }

    /// Every entry of a machine that is entered more than once.
    private var duplicateHosts: [Host] { Host.duplicates(app.vault.hosts).flatMap(\.1) }

    private var groups: [(String, [Host])] {
        let q = search.trimmingCharacters(in: .whitespaces).lowercased()
        var matching = app.vault.hosts.filter { filter.keeps($0) && $0.matches(q) }
        if filter == .recent {
            matching.sort { $0.lastConnected > $1.lastConnected }
            return matching.isEmpty ? [] : [("", matching)]
        }
        if case .group = filter {
            return matching.isEmpty ? [] : [("", matching)]
        }
        if filter == .duplicates {
            // One section per machine, named by where it is.
            let shown = Set(matching.map(\.id))
            return Host.duplicates(app.vault.hosts).compactMap { key, hs in
                let left = hs.filter { shown.contains($0.id) }
                return left.isEmpty ? nil : ("\(key) – \(hs.count)×", left)
            }
        }
        var out: [(String, [Host])] = []
        for g in app.vault.groups {
            let hs = matching.filter { $0.group.trimmingCharacters(in: .whitespaces) == g }
            if !hs.isEmpty { out.append((g, hs)) }
        }
        let loose = matching.filter { $0.group.trimmingCharacters(in: .whitespaces).isEmpty }
        if !loose.isEmpty { out.append((out.isEmpty ? "" : tr("Ohne Gruppe", "No group"), loose)) }
        return out
    }

    /// Opens one way to a host: SSH in the terminal, a web page inside the app, the
    /// others in the app that speaks that protocol.
    /// Goes on with the host as it is to be reached: with its second address when the
    /// first one doesn't answer and the second does – and says so.
    private func routed(_ h: Host, _ kind: Reach.Kind, _ go: @escaping @MainActor (Host) -> Void) {
        guard !h.address2.trimmingCharacters(in: .whitespaces).isEmpty else {
            go(h)
            return
        }
        Task {
            let r = await Reach.route(h, kind: kind, sshConfig: app.sshConfig)
            if r.second {
                routeNote = tr("\(h.displayName): \(h.address) antwortet nicht – verbunden wird über die zweite Adresse \(r.host.address)", "\(h.displayName): \(h.address) is not responding – connecting via the second address \(r.host.address)")
            }
            go(r.host)
        }
    }

    private func openFiles(_ h: Host, share: Bool) {
        guard share ? Tresor.neededForShare(h) : Tresor.needed(h, .ssh, app: app) else { return openFilesNow(h, share: share) }
        Task {
            let (one, why) = share ? await Tresor.shared.filledForShare(h) : await Tresor.shared.filled(h, .ssh, app: app)
            if let why { await TopNote.tell(h.displayName, why) }
            if let one { openFilesNow(one, share: share) }
        }
    }

    private func openFilesNow(_ h: Host, share: Bool) {
        routed(h, share ? .smb : .ssh) { files = share ? FilesTarget(host: $0, kind: .smb) : FilesTarget(host: $0) }
    }

    /// With the password of the host's Vaultwarden entry, where it has none of its own.
    private func open(_ h: Host, _ way: Way, _ index: Int) {
        guard Tresor.needed(h, way, app: app) else { return openNow(h, way, index) }
        Task {
            let (one, why) = await Tresor.shared.filled(h, way, app: app)
            if let why { await TopNote.tell(h.displayName, why) }
            if let one { openNow(one, way, index) }
        }
    }

    private func openNow(_ h: Host, _ way: Way, _ index: Int) {
        if way == .vnc, !h.address2.trimmingCharacters(in: .whitespaces).isEmpty {
            // The way is chosen first; then this runs again with the host as it is reached.
            routed(h, .vnc) { r in
                var one = r
                one.address2 = ""
                openNow(one, .vnc, index)
            }
            return
        }
        switch way {
        case .ssh:
            routed(h, .ssh) { r in
                let s = app.openSession(for: r)
                path.append(.session(s.id))
            }
        case .web:
            guard h.web.indices.contains(index) else { return }
            let page = h.web[index]
            guard !page.url.trimmingCharacters(in: .whitespaces).isEmpty else {
                notice = tr("Die Adresse der Weboberfläche fehlt (Host bearbeiten › Web).", "The address of the web interface is missing (Edit host › Web).")
                return
            }
            app.noteConnection(h, target: page.origin, kind: "Web")
            web = WebTarget(title: "\(h.displayName) · \(page.displayName)", login: page)
        case .vnc:
            // Built in: the Mac's Screen Sharing and other VNC servers, no other app needed.
            let typed = h.address.trimmingCharacters(in: .whitespaces)
            let addr = SSHConfig.resolve(typed, in: app.sshConfig).hostName ?? typed
            guard !addr.isEmpty else {
                notice = tr("Für VNC fehlt die Adresse am Host.", "The host has no address for VNC.")
                return
            }
            app.noteConnection(h, target: addr, kind: "VNC")
            vncTarget = VNCTarget(title: "\(h.displayName) · VNC", host: addr, port: h.vncPort == 0 ? 5900 : h.vncPort,
                                  user: h.vncUser, password: h.vncPassword, viewOnly: h.vncViewOnly, clipboard: app.vault.safety.vncClipboard(for: h.vncClipboard))
        case .rustdesk:
            // Built in: the peer's screen inside the app, no RustDesk app needed.
            let made = RustDeskTarget.make(for: h, server: app.vault.rustdeskServer, sshConfig: app.sshConfig)
            guard let t = made.target else {
                notice = made.missing
                return
            }
            app.noteConnection(h, target: t.peer, kind: "RustDesk")
            rustdesk = t
        case .rdp:
            // Built in: the Windows machine's screen inside the app, no Windows App needed.
            routed(h, .rdp) { r in
                let made = RdpTarget.make(for: r, sshConfig: app.sshConfig)
                guard let t = made.target else {
                    notice = made.missing
                    return
                }
                app.noteConnection(r, target: t.host, kind: way.name)
                rdp = t
            }
        case .powershell:
            notice = tr("PowerShell-Fernzugriff gibt es nur am PC und am Mac.", "PowerShell remoting is only available on PC and Mac.")
        default:
            // TeamViewer's second row: the stored session link. It is an https address, so
            // it opens in TeamViewer where that is installed and in the browser otherwise.
            if way == .teamviewer, index == 1 {
                guard let link = Host.teamviewerSessionLink(h.teamviewerLink) else {
                    notice = tr("Der Sitzungslink ist kein https-Link von teamviewer.com (Host bearbeiten › TeamViewer).", "The session link is not an https link from teamviewer.com (Edit host › TeamViewer).")
                    return
                }
                app.noteConnection(h, target: tr("Sitzungslink", "Session link"), kind: way.name)
                openURL(link)
                return
            }
            guard let url = h.link(for: way, sshConfig: app.sshConfig) else {
                notice = way == .teamviewer
                    ? tr("Für TeamViewer fehlt die ID oder ein Sitzungslink (Host bearbeiten › TeamViewer).", "TeamViewer needs an ID or a session link (Edit host › TeamViewer).")
                    : tr("Für \(way.name) fehlt eine Angabe am Host.", "The host is missing details for \(way.name).")
                return
            }
            // The history never shows the session link itself: it can carry a token.
            let byLink = way == .teamviewer && url.scheme?.lowercased() == "https"
            app.noteConnection(h, target: byLink ? tr("Sitzungslink", "Session link") : h.address, kind: way.name)
            openURL(url) { ok in
                guard !ok else { return }
                if way == .teamviewer {
                    teamviewerMissing = h
                } else {
                    notice = tr("Dafür ist auf diesem Gerät keine App installiert, die \(way.name) öffnet.", "No app that opens \(way.name) is installed on this device.")
                }
            }
        }
    }

    private func toggleFavorite(_ h: Host) {
        var c = h
        c.favorite.toggle()
        app.upsert(c)
    }

    private func duplicate(_ h: Host) {
        var copy = h
        copy.id = 0
        copy.label = tr("\(h.displayName) Kopie", "\(h.displayName) copy")
        copy.lastConnected = 0
        editing = copy
    }

    /// What the search line reads as `benutzer@adresse[:port]`, when no host matches.
    private var quickTarget: Host? {
        var text = search.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty, !text.contains(" ") || text.hasPrefix("ssh ") else { return nil }
        if text.hasPrefix("ssh ") { text = String(text.dropFirst(4)).trimmingCharacters(in: .whitespaces) }
        guard !text.isEmpty, !text.contains(" ") else { return nil }
        var h = Host()
        var rest = text
        if let at = rest.firstIndex(of: "@") {
            h.username = String(rest[..<at])
            rest = String(rest[rest.index(after: at)...])
        }
        if let colon = rest.lastIndex(of: ":"), let port = Int(rest[rest.index(after: colon)...]) {
            h.port = port
            rest = String(rest[..<colon])
        }
        guard !rest.isEmpty else { return nil }
        h.address = rest
        h.label = text
        return h.trouble == nil ? h : nil
    }

    private func quickConnect() {
        guard let h = quickTarget else { return }
        search = ""
        let s = app.openSession(for: h)
        path.append(.session(s.id))
    }
}

/// How things stand: one sentence, and what needs a look.
struct HostsLage: View {
    @EnvironmentObject var app: AppState
    @EnvironmentObject var sync: SyncEngine

    var body: some View {
        // Each session tells its own state; the counting view watches them all.
        SessionStates(sessions: app.sessions) { states in
            let broken = states.filter { $0 == .rot || $0 == .gelb }.count
            let live = states.filter { $0 == .gruen }.count
            let lage = sync.lage
            let syncBad = lage.zustand == .gelb || lage.zustand == .rot
            let state: HausZustand = broken > 0 || syncBad ? .gelb : live > 0 || lage.zustand == .gruen ? .gruen : .grau
            HausLage(zustand: state, satz: sentence(broken, live, syncBad, lage.satz), zeile: line(counted: broken > 0 || syncBad || live > 0), punkte: points(broken, syncBad, lage.satz))
        }
    }

    private var hosts: String {
        let n = app.vault.hosts.count
        return n == 1 ? tr("1 Host", "1 host") : tr("\(n) Hosts", "\(n) hosts")
    }

    private func sentence(_ broken: Int, _ live: Int, _ syncBad: Bool, _ syncText: String) -> String {
        if broken > 0 { return broken == 1 ? tr("Eine Sitzung braucht Sie", "One session needs you") : tr("\(broken) Sitzungen brauchen Sie", "\(broken) sessions need you") }
        if syncBad { return syncText }
        if live > 0 { return live == 1 ? tr("Eine Sitzung ist offen", "One session is open") : tr("\(live) Sitzungen sind offen", "\(live) sessions are open") }
        return tr("\(hosts) bereit", "\(hosts) ready")
    }

    /// `counted`: the sentence speaks of something else, so the number of hosts goes here.
    private func line(counted: Bool) -> String {
        var parts = counted ? [hosts] : []
        if let last = app.vault.hosts.filter({ $0.lastConnected > 0 }).max(by: { $0.lastConnected < $1.lastConnected }) {
            parts.append(tr("zuletzt \(last.displayName), \(ago(last.lastConnected))", "last \(last.displayName), \(ago(last.lastConnected))"))
        }
        if sync.lage.zustand == .gruen || !sync.config.enabled { parts.append(sync.lage.kurz) }
        return parts.joined(separator: " · ")
    }

    private func points(_ broken: Int, _ syncBad: Bool, _ syncText: String) -> [String] {
        broken > 0 && syncBad ? [syncText] : []
    }
}

/// Gives its content the states of all sessions, and draws anew when one changes.
struct SessionStates<Inhalt: View>: View {
    let sessions: [TerminalSession]
    @ViewBuilder let inhalt: ([HausZustand]) -> Inhalt
    @State private var states: [HausZustand]?

    var body: some View {
        inhalt(states ?? sessions.map(\.status.zustand))
            .background {
                ZStack { ForEach(sessions) { Probe(session: $0) } }.accessibilityHidden(true)
            }
            .onPreferenceChange(StatesKey.self) { new in states = new }
    }

    /// Watches one session; nothing to see.
    private struct Probe: View {
        @ObservedObject var session: TerminalSession
        var body: some View { Color.clear.preference(key: StatesKey.self, value: [session.status.zustand]) }
    }

    private struct StatesKey: PreferenceKey {
        static var defaultValue: [HausZustand] { [] }
        static func reduce(value: inout [HausZustand], nextValue: () -> [HausZustand]) { value += nextValue() }
    }
}

/// A pictogram to tap: one way to the host, in its colour.
struct WayButton: View {
    let symbol: String
    let color: Color
    let name: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(color)
                .frame(width: 44, height: 44)
                .background { RoundedRectangle(cornerRadius: 10).fill(color.opacity(0.16)) }
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(name)
    }
}

struct HostRow: View {
    let host: Host
    let open: (Way, Int) -> Void
    let tap: () -> Void
    /// "Aufwecken": shown as a button when the host has a MAC address.
    var wake: (() -> Void)? = nil

    private struct Entry: Identifiable {
        let id: String
        let symbol: String
        let color: Color
        let name: String
        let action: () -> Void
    }

    /// One button per way; a web host gets one per page (up to two here).
    private var entries: [Entry] {
        var out: [Entry] = []
        if let wake, WakePlan.macHex(host.mac) != nil {
            out.append(Entry(id: "wake", symbol: "power", color: Haus.gelb, name: tr("Aufwecken", "Wake"), action: wake))
        }
        for w in host.ways where w != .powershell {
            if w == .web {
                for (i, page) in host.web.prefix(2).enumerated() {
                    out.append(Entry(id: "web\(i)", symbol: w.symbol, color: w.color, name: tr("\(page.displayName) öffnen", "Open \(page.displayName)")) { open(.web, i) })
                }
            } else {
                out.append(Entry(id: w.rawValue, symbol: w.symbol, color: w.color, name: tr("\(w.name) öffnen", "Open \(w.name)")) { open(w, 0) })
            }
        }
        return out
    }

    var body: some View {
        let all = entries
        // Beside the name where there is room, otherwise below it: the name is never cut
        // short for the buttons. What doesn't fit there either goes into a menu.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                name
                Spacer(minLength: 8)
                buttons(all, most: all.count)
            }
            if !all.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 12) { name; Spacer(minLength: 0) }
                    buttons(all, most: all.count)
                }
                .frame(minWidth: CGFloat(all.count) * 51 - 7, alignment: .leading)
            }
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) { name; Spacer(minLength: 0) }
                buttons(all, most: 4)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: tap)
        .accessibilityElement(children: .contain)
        .padding(.vertical, 4)
    }

    private var name: some View {
        HStack(spacing: 12) {
            // The host's own colour, as someone picked it.
            HausBild(symbol: host.kindSymbol, farbe: Theme.hostColor(host.color))
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(host.displayName).font(.body.weight(.medium)).foregroundStyle(Haus.text)
                    if host.favorite {
                        Image(systemName: "star.fill").font(.footnote).foregroundStyle(Haus.gelb).accessibilityLabel(tr("Favorit", "Favorite"))
                    }
                }
                Text(host.subtitle)
                    .font(.footnote.monospaced())
                    .foregroundStyle(Haus.leise)
            }
            .lineLimit(1)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction(.default, tap)
        }
    }

    private func buttons(_ all: [Entry], most: Int) -> some View {
        HStack(spacing: 7) {
            ForEach(all.prefix(most)) { e in WayButton(symbol: e.symbol, color: e.color, name: e.name, action: e.action) }
            if all.count > most {
                Menu {
                    ForEach(all.dropFirst(most)) { e in Button(e.name, systemImage: e.symbol, action: e.action) }
                } label: {
                    Image(systemName: "ellipsis").font(.subheadline.weight(.medium)).foregroundStyle(Haus.text).frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .accessibilityLabel(tr("Weitere Wege", "More ways"))
            }
        }
    }
}

struct SessionRow: View {
    @ObservedObject var session: TerminalSession

    var body: some View {
        HStack(spacing: 12) {
            HausForm(session.status.zustand)
            VStack(alignment: .leading, spacing: 2) {
                Text(session.title).fontWeight(.medium).foregroundStyle(Haus.text).lineLimit(1)
                Text(session.status.wort).font(.footnote).foregroundStyle(Haus.leise)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
    }
}

/// Everything about one host: its connections, facts and notes.
struct HostDetail: View {
    let host: Host
    let open: (Way, Int) -> Void
    /// Opens the host's files (SFTP over the SSH profile).
    let files: () -> Void
    /// Opens the host's file share (SMB). Not one of the `Way`s: those are the
    /// kinds of connection the PC and the Mac know by name.
    let share: () -> Void
    /// Shows what answers and what doesn't ("Verbindung prüfen").
    let check: () -> Void
    let edit: () -> Void
    let favorite: () -> Void
    /// The machine answers after "Wecken und verbinden", and "Schlafen legen".
    let wokeUp: (WakeWish, Bool) -> Void
    let sleep: () -> Void
    @State private var waking: WakeWish?

    var body: some View {
        HausListe {
            Section {
                HStack(spacing: 14) {
                    HausBild(symbol: host.kindSymbol, farbe: Theme.hostColor(host.color))
                    VStack(alignment: .leading, spacing: 3) {
                        Text(host.displayName).font(.title3.weight(.semibold))
                        Text(host.subtitle).font(.footnote.monospaced()).foregroundStyle(Haus.leise)
                    }
                }
                .padding(.vertical, 4)
            }
            Section {
                if host.ways.isEmpty && !host.smb {
                    Text(tr("Noch keine eingerichtet – unter „Bearbeiten“ einschalten.", "None set up yet – turn them on under “Edit”.")).foregroundStyle(Haus.leise)
                }
                ForEach(host.ways) { w in
                    if w == .web {
                        ForEach(Array(host.web.enumerated()), id: \.offset) { i, page in
                            ConnectionRow(way: .web, title: page.displayName, detail: page.origin + (page.fill ? tr("  ·  Anmeldung wird ausgefüllt", "  ·  login is filled in") : "")) { open(.web, i) }
                        }
                    } else if w == .powershell {
                        ConnectionRow(way: w, title: w.name, detail: tr("nur am PC und am Mac", "only on PC and Mac"), enabled: false) {}
                    } else {
                        ConnectionRow(way: w, title: w.name, detail: target(w)) { open(w, 0) }
                        if w == .teamviewer, !host.teamviewerId.filter({ $0.isNumber }).isEmpty, Host.teamviewerSessionLink(host.teamviewerLink) != nil {
                            ConnectionRow(symbol: "link", color: w.color, title: tr("TeamViewer-Sitzungslink", "TeamViewer session link"), detail: tr("öffnet TeamViewer oder den Browser", "opens TeamViewer or the browser")) { open(.teamviewer, 1) }
                        }
                        if w == .ssh {
                            ConnectionRow(symbol: "folder", color: w.color, title: tr("Dateien", "Files"), detail: "SFTP · \(host.subtitle)", action: files)
                        }
                    }
                }
                if host.smb {
                    ConnectionRow(symbol: Host.shareSymbol, color: Host.shareColor, title: tr("Dateifreigabe", "File share"), detail: host.shareLink(host.address.trimmingCharacters(in: .whitespaces)), action: share)
                }
                if let mac = WakePlan.macHex(host.mac) {
                    ConnectionRow(symbol: "power", color: Haus.gelb, title: tr("Aufwecken", "Wake"), detail: "Wake-on-LAN · \(WakePlan.pretty(mac))") { waking = WakeWish(host: host) }
                    if let way = host.firstWay {
                        ConnectionRow(symbol: "bolt", color: Haus.gelb, title: tr("Wecken und verbinden", "Wake and connect"), detail: tr("wartet auf den Rechner, dann \(way.name)", "waits for the computer, then \(way.name)")) { waking = WakeWish(host: host, way: way) }
                    }
                }
                if Sleeper.can(host) {
                    ConnectionRow(symbol: "moon", color: Haus.gelb, title: tr("Schlafen legen", "Put to sleep"), detail: host.sleepCommand, action: sleep)
                }
            } header: {
                Text(tr("Verbindungen", "Connections"))
            }
            Section {
                if !host.group.isEmpty { LabeledContent(tr("Gruppe", "Group"), value: host.group) }
                if !host.tagList.isEmpty { LabeledContent("Tags", value: host.tagList.joined(separator: ", ")) }
                if !host.jumpHost.isEmpty { LabeledContent(tr("Sprung-Host", "Jump host"), value: host.jumpHost) }
                if !host.keyName.isEmpty && host.identityFile != "-" { LabeledContent(tr("Schlüssel", "Key"), value: host.keyName) }
                if !host.address2.trimmingCharacters(in: .whitespaces).isEmpty {
                    LabeledContent(tr("Zweite Adresse", "Second address"), value: host.address2)
                }
                // A session that really stood, and the last try (which may have failed).
                if host.lastOk > 0 { LabeledContent(tr("Letzte Sitzung", "Last session"), value: ago(host.lastOk)) }
                LabeledContent(host.lastOk > 0 ? tr("Letzter Versuch", "Last attempt") : tr("Zuletzt", "Recent"), value: host.lastConnected > 0 ? ago(host.lastConnected) : tr("noch nie", "never"))
                if !host.address.trimmingCharacters(in: .whitespaces).isEmpty || !host.web.isEmpty {
                    Button { check() } label: { Label(tr("Verbindung prüfen", "Check connection"), systemImage: "stethoscope") }
                }
            } header: {
                Text(tr("Angaben", "Details"))
            }
            if !host.notes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Section {
                    Text(host.notes)
                } header: {
                    Text(tr("Notizen", "Notes"))
                }
            }
        }
        .wakeFlow($waking, then: wokeUp)
        .navigationTitle(host.displayName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button(action: favorite) { Label(host.favorite ? tr("Aus den Favoriten nehmen", "Remove from favorites") : tr("Zu den Favoriten", "Add to favorites"), systemImage: host.favorite ? "star.fill" : "star") }
                    .tint(host.favorite ? Haus.gelb : Haus.mint)
                Button(tr("Bearbeiten", "Edit"), action: edit)
            }
        }
    }

    private func target(_ w: Way) -> String {
        switch w {
        case .ssh: return host.subtitle
        case .rdp: return host.address + (host.rdpPort == 0 || host.rdpPort == 3389 ? "" : ":\(host.rdpPort)")
        case .vnc: return host.address + (host.vncPort == 0 || host.vncPort == 5900 ? "" : ":\(host.vncPort)")
        case .rustdesk: return host.rustdeskId.isEmpty ? host.address : host.rustdeskId
        case .teamviewer:
            let id = host.teamviewerId.filter { $0.isNumber }
            return id.isEmpty && Host.teamviewerSessionLink(host.teamviewerLink) != nil ? tr("Sitzungslink", "Session link") : host.teamviewerId
        default: return ""
        }
    }
}

/// The name of a kind of connection with its pictogram in its colour (host editor).
struct VerbindungsTitel: View {
    let title: String
    let symbol: String
    let color: Color
    init(_ title: String, symbol: String, color: Color) {
        self.title = title
        self.symbol = symbol
        self.color = color
    }
    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: symbol)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(color)
                .frame(width: 32, height: 32)
                .background(color.opacity(0.16), in: RoundedRectangle(cornerRadius: 8))
                .accessibilityHidden(true)
            Text(title)
        }
    }
}

struct ConnectionRow: View {
    let symbol: String
    let color: Color
    let title: String
    let detail: String
    var enabled = true
    let action: () -> Void

    init(way: Way, title: String, detail: String, enabled: Bool = true, action: @escaping () -> Void) {
        self.init(symbol: way.symbol, color: way.color, title: title, detail: detail, enabled: enabled, action: action)
    }

    /// A row that is not one of the ways (the host's files).
    init(symbol: String, color: Color, title: String, detail: String, enabled: Bool = true, action: @escaping () -> Void) {
        self.symbol = symbol
        self.color = color
        self.title = title
        self.detail = detail
        self.enabled = enabled
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                HausBild(symbol: symbol, farbe: color)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).fontWeight(.medium).foregroundStyle(Haus.text)
                    Text(detail).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(1).minimumScaleFactor(0.75)
                }
                Spacer()
                if enabled {
                    Image(systemName: "chevron.right").font(.footnote).foregroundStyle(Haus.sehrLeise)
                }
            }
        }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.55)
    }
}

/// The host editor: one section per way to reach the host, each with its switch.
struct HostEditor: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @State var host: Host
    @State private var trouble: String?

    private static let kinds: [(String, String)] = [
        ("", "Server"), ("linux", "Linux"), ("windows", "Windows"), ("mac", "Mac"),
        ("vm", "Wirt / VM"), ("nas", "Speicher"), ("router", "Netzgerät"), ("cloud", "Cloud"),
    ]

    /// Ready-made web pages: name, scheme, port, user, own certificate.
    private static let templates: [(String, String, String, String, Bool)] = [
        ("Proxmox VE", "https", "8006", "root@pam", true),
        ("Proxmox Backup Server", "https", "8007", "root@pam", true),
        ("FRITZ!Box / Router", "http", "", "", false),
        ("Unraid", "http", "", "root", false),
        ("Portainer", "https", "9443", "admin", true),
        ("Eigene Seite (https)", "https", "", "", false),
    ]

    private var keyOptions: [(String, String)] {
        [("", tr("Standard (id_ed25519 / id_rsa)", "Default (id_ed25519 / id_rsa)")), ("-", tr("Passwort beim Verbinden", "Password when connecting"))]
            + app.keys.map { ($0.name, $0.name) }
    }

    private var canSave: Bool {
        !host.address.trimmingCharacters(in: .whitespaces).isEmpty || host.rustdesk || host.teamviewer || !host.web.isEmpty
    }

    var body: some View {
        NavigationStack {
            HausFormular {
                Section(tr("Allgemein", "General")) {
                    TextField(tr("Bezeichnung", "Label"), text: $host.label, prompt: Text(tr("z. B. Webserver", "e.g. Web server"))).beschriftet(tr("Bezeichnung", "Label"))
                    TextField(tr("Adresse", "Address"), text: $host.address, prompt: Text(tr("IP, Name oder SSH-Alias", "IP, name or SSH alias"))).beschriftet(tr("Adresse", "Address"))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    // Taken when the first one doesn't answer (away from home, say).
                    TextField(tr("Zweite Adresse", "Second address"), text: $host.address2, prompt: Text(tr("optional, z. B. Tailscale-Name", "optional, e.g. Tailscale name"))).beschriftet(tr("Zweite Adresse", "Second address"))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Picker(tr("Art", "Type"), selection: $host.kind) {
                        ForEach(Self.kinds, id: \.0) { key, name in Text(tr(name)).tag(key) }
                    }
                    TextField(tr("Gruppe", "Group"), text: $host.group, prompt: Text(tr("optional", "optional"))).beschriftet(tr("Gruppe", "Group"))
                    TextField("Tags", text: $host.tags, prompt: Text(tr("durch Komma getrennt", "separated by commas"))).beschriftet("Tags")
                        .textInputAutocapitalization(.never)
                    Toggle(tr("Favorit", "Favorite"), isOn: $host.favorite)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(tr("Farbe", "Color")).font(.footnote).foregroundStyle(Haus.leise)
                        HStack {
                            ForEach(0..<Theme.hostColors.count, id: \.self) { i in
                                let on = ((host.color % Theme.hostColors.count) + Theme.hostColors.count) % Theme.hostColors.count == i
                                Button { host.color = i } label: {
                                    Circle()
                                        .fill(Theme.hostColor(i))
                                        .frame(width: 26, height: 26)
                                        .overlay { if on { Image(systemName: "checkmark").font(.footnote.weight(.bold)).foregroundStyle(Haus.grund) } }
                                        .overlay(Circle().stroke(Haus.text, lineWidth: on ? 2 : 0).padding(-3))
                                        .frame(maxWidth: .infinity, minHeight: 44)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel(tr("Farbe \(i + 1)", "Color \(i + 1)"))
                                .accessibilityAddTraits(on ? .isSelected : [])
                            }
                        }
                    }
                }

                Section {
                    Toggle(isOn: $host.ssh) { VerbindungsTitel("SSH", symbol: Way.ssh.symbol, color: Way.ssh.color) }
                    if host.ssh {
                        TextField(tr("Benutzername", "Username"), text: $host.username, prompt: Text(verbatim: "")).beschriftet(tr("Benutzername", "Username"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        portRow("Port", $host.port, 22)
                        Picker(tr("Anmeldung", "Login"), selection: $host.identityFile) {
                            ForEach(keyOptions, id: \.0) { value, label in
                                Text(label).tag(value)
                            }
                            if !host.identityFile.isEmpty && host.identityFile != "-"
                                && !keyOptions.contains(where: { $0.0 == host.identityFile }) {
                                Text(tr("\(host.keyName) (vom PC)", "\(host.keyName) (from the PC)")).tag(host.identityFile)
                            }
                        }
                        SecureField(tr("Kennwort", "Password"), text: $host.password, prompt: Text(tr("nur ohne Schlüssel", "only without a key"))).beschriftet(tr("Kennwort", "Password"))
                        TextField(tr("Nach Anmeldung ausführen", "Run after login"), text: $host.startupCommand, prompt: Text(tr("optional", "optional"))).beschriftet(tr("Nach Anmeldung ausführen", "Run after login"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .font(.system(.body, design: .monospaced))
                    }
                }

                Section {
                    Toggle(isOn: $host.rdp) { VerbindungsTitel(tr("Remotedesktop", "Remote Desktop"), symbol: Way.rdp.symbol, color: Way.rdp.color) }
                        .onChange(of: host.rdp) { _, on in
                            if on && host.rdpPort == 0 { host.rdpPort = 3389 }
                            // Remote Desktop is new for this host: it starts like a new one.
                            if on && host.rdpShare == nil && app.vault.host(host.id)?.rdp != true { host.rdpShare = app.vault.safety.rdpShareNew }
                        }
                    if host.rdp {
                        portRow("Port", $host.rdpPort, 3389)
                        TextField(tr("Windows-Benutzer", "Windows user"), text: $host.windowsUser, prompt: Text(verbatim: "")).beschriftet(tr("Windows-Benutzer", "Windows user"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField(tr("Windows-Kennwort", "Windows password"), text: $host.windowsPassword, prompt: Text(tr("optional", "optional"))).beschriftet(tr("Windows-Kennwort", "Windows password"))
                        DisclosureGroup(tr("Freigaben", "Sharing")) {
                            RdpShareToggles(share: Binding(get: { host.rdpShare ?? .all }, set: { host.rdpShare = $0 }))
                            Text(tr("Was der entfernte Rechner benutzen darf. Auf iPhone und iPad gibt es nur die Zwischenablage; das Übrige gilt am Rechner.", "What the remote computer may use. On iPhone and iPad there is only the clipboard; the rest applies on the computer.")).font(.footnote).foregroundStyle(Haus.leise)
                        }
                    }
                } footer: {
                    if host.rdp { HausFuss(tr("Öffnet den Rechner in dieser App. Ohne Kennwort fragt die App beim Verbinden; ein Benutzer aus einer Domäne als DOMÄNE\\benutzer.", "Opens the computer inside this app. Without a password the app asks when connecting; enter a domain user as DOMAIN\\user.")) }
                }

                Section {
                    Toggle(isOn: $host.smb) { VerbindungsTitel(tr("Dateifreigabe (SMB)", "File share (SMB)"), symbol: Host.shareSymbol, color: Host.shareColor) }
                    if host.smb {
                        TextField(tr("Freigabe", "Share"), text: $host.smbShare, prompt: Text(tr("z. B. Daten oder Daten/Bilder", "e.g. Data or Data/Pictures"))).beschriftet(tr("Freigabe", "Share"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        TextField(tr("Benutzer", "User"), text: $host.windowsUser, prompt: Text(tr("leer = SSH-Benutzer", "empty = SSH user"))).beschriftet(tr("Benutzer", "User"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField(tr("Kennwort", "Password"), text: $host.windowsPassword, prompt: Text(tr("leer = SSH-Kennwort", "empty = SSH password"))).beschriftet(tr("Kennwort", "Password"))
                    }
                } footer: {
                    if host.smb {
                        HausFuss(tr("Ohne Freigabe zeigt die App die Freigaben des Servers zur Auswahl. Benutzer und Kennwort sind dieselben wie bei Remotedesktop; ohne gespeichertes Kennwort fragt die App beim Öffnen.", "Without a share, the app lists the server's shares to choose from. User and password are the same as for Remote Desktop; without a saved password the app asks when opening."))
                    }
                }

                Section {
                    Toggle(isOn: $host.vnc) { VerbindungsTitel(tr("VNC / Bildschirmfreigabe", "VNC / Screen Sharing"), symbol: Way.vnc.symbol, color: Way.vnc.color) }
                        .onChange(of: host.vnc) { _, on in
                            if on && host.vncPort == 0 { host.vncPort = 5900 }
                        }
                    if host.vnc {
                        portRow("Port", $host.vncPort, 5900)
                        TextField(tr("Benutzer (Mac)", "User (Mac)"), text: $host.vncUser, prompt: Text(verbatim: "")).beschriftet(tr("Benutzer (Mac)", "User (Mac)"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField(tr("Kennwort", "Password"), text: $host.vncPassword, prompt: Text(verbatim: "")).beschriftet(tr("Kennwort", "Password"))
                        Picker(tr("Zwischenablage", "Clipboard"), selection: $host.vncClipboard) {
                            Text(tr("Wie eingestellt", "As in settings")).tag("")
                            ForEach(VncClipboard.allCases, id: \.self) { Text($0.label).tag($0.rawValue) }
                        }
                        Text(tr("VNC überträgt Bild und Eingaben unverschlüsselt. Außerhalb des eigenen Netzes hilft ein SSH-Tunnel oder ein VPN.", "VNC transmits the picture and input unencrypted. Outside your own network, an SSH tunnel or a VPN helps.")).font(.footnote).foregroundStyle(Haus.leise)
                    }
                } footer: {
                    if host.vnc { HausFuss(tr("Öffnet den Bildschirm in dieser App. Am Mac mit Benutzer und Kennwort des Macs (Bildschirmfreigabe), sonst genügt das VNC-Kennwort.", "Opens the screen inside this app. On a Mac with the Mac's user and password (Screen Sharing), otherwise the VNC password is enough.")) }
                }

                Section {
                    Toggle(isOn: $host.rustdesk) { VerbindungsTitel("RustDesk", symbol: Way.rustdesk.symbol, color: Way.rustdesk.color) }
                    if host.rustdesk {
                        TextField(tr("RustDesk-ID", "RustDesk ID"), text: $host.rustdeskId, prompt: Text(tr("leer = Adresse", "empty = address"))).beschriftet(tr("RustDesk-ID", "RustDesk ID"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField(tr("Kennwort", "Password"), text: $host.rustdeskPassword, prompt: Text(verbatim: "")).beschriftet(tr("Kennwort", "Password"))
                    }
                }

                Section {
                    Toggle(isOn: $host.teamviewer) { VerbindungsTitel("TeamViewer", symbol: Way.teamviewer.symbol, color: Way.teamviewer.color) }
                    if host.teamviewer {
                        TextField(tr("TeamViewer-ID", "TeamViewer ID"), text: $host.teamviewerId, prompt: Text(verbatim: "")).beschriftet(tr("TeamViewer-ID", "TeamViewer ID"))
                            .keyboardType(.numbersAndPunctuation)
                        SecureField(tr("Kennwort", "Password"), text: $host.teamviewerPassword, prompt: Text(verbatim: "")).beschriftet(tr("Kennwort", "Password"))
                        TextField(tr("Sitzungslink", "Session link"), text: $host.teamviewerLink, prompt: Text(tr("optional", "optional"))).beschriftet(tr("Sitzungslink", "Session link"))
                            .keyboardType(.URL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        if !host.teamviewerLink.trimmingCharacters(in: .whitespaces).isEmpty && Host.teamviewerSessionLink(host.teamviewerLink) == nil {
                            Text(tr("Geöffnet werden nur https-Links von teamviewer.com.", "Only https links from teamviewer.com are opened.")).font(.footnote).foregroundStyle(Haus.rotText)
                        }
                    }
                }

                ForEach($host.web.indices, id: \.self) { i in
                    Section {
                        TextField("Name", text: $host.web[i].label, prompt: Text(tr("z. B. Proxmox", "e.g. Proxmox"))).beschriftet("Name")
                        TextField(tr("Adresse", "Address"), text: $host.web[i].url, prompt: Text("https://192.168.1.10:8006")).beschriftet(tr("Adresse", "Address"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .font(.system(.body, design: .monospaced))
                        TextField(tr("Benutzer", "User"), text: $host.web[i].username, prompt: Text(verbatim: "")).beschriftet(tr("Benutzer", "User"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField(tr("Kennwort", "Password"), text: $host.web[i].password, prompt: Text(verbatim: "")).beschriftet(tr("Kennwort", "Password"))
                        Toggle(tr("Anmeldung ausfüllen", "Fill in login"), isOn: $host.web[i].fill)
                        if host.web[i].fill {
                            Toggle(tr("… und gleich anmelden", "… and sign in right away"), isOn: $host.web[i].submit)
                        }
                        Toggle(tr("Eigenes Zertifikat annehmen", "Accept self-signed certificate"), isOn: $host.web[i].selfSigned)
                        Button(tr("Seite entfernen", "Remove page"), role: .destructive) { host.web.remove(at: i) }
                    } header: {
                        VerbindungsTitel(tr("Web · Seite \(i + 1)", "Web · Page \(i + 1)"), symbol: Way.web.symbol, color: Way.web.color)
                    }
                }

                Section {
                    Menu {
                        ForEach(Self.templates, id: \.0) { t in
                            Button(tr(t.0)) { addPage(t) }
                        }
                    } label: {
                        Label(tr("Weboberfläche hinzufügen", "Add web interface"), systemImage: "plus.circle")
                    }
                } footer: {
                    HausFuss(tr("Die Anmeldung wird nur auf genau der gespeicherten Adresse eingetragen. Kennwörter liegen verschlüsselt im Tresor und werden Ende-zu-Ende verschlüsselt synchronisiert.", "The login is filled in only at exactly the saved address. Passwords are kept encrypted in the vault and are synced with end-to-end encryption."))
                }

                Section {
                    TextField(tr("MAC-Adresse", "MAC address"), text: $host.mac, prompt: Text("00:11:22:33:44:55")).beschriftet(tr("MAC-Adresse", "MAC address"))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(.system(.body, design: .monospaced))
                    if !host.mac.trimmingCharacters(in: .whitespaces).isEmpty && WakePlan.macHex(host.mac) == nil {
                        Text(tr("Keine MAC-Adresse lesbar – zwölf Hex-Ziffern, getrennt durch : oder -.", "Not a readable MAC address – twelve hex digits, separated by : or -.")).font(.footnote).foregroundStyle(Theme.warn)
                    }
                } header: {
                    Text(tr("Aufwecken (Wake-on-LAN)", "Wake (Wake-on-LAN)"))
                } footer: {
                        HausFuss(tr("Mit der MAC-Adresse lässt sich der Rechner aus dem Ruhezustand wecken – vom iPhone/iPad aus über einen Weckhost im Heimnetz per SSH, nur zu Hause (Einstellungen › Aufwecken).", "With the MAC address the computer can be woken from sleep – from the iPhone/iPad via a wake host on the home network over SSH, at home only (Settings › Wake)."))
                }

                if host.ssh {
                    Section {
                        TextField(tr("Befehl", "Command"), text: $host.sleepCommand, prompt: Text(Sleeper.example(host.kind))).beschriftet(tr("Befehl", "Command"))
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .font(.system(.body, design: .monospaced))
                    } header: {
                        Text(tr("Schlafen legen", "Put to sleep"))
                    } footer: {
                        HausFuss(host.kind == "windows"
                            ? tr("Läuft per SSH, wenn der Rechner für eine Verbindung geweckt wurde und sie zu Ende ist. Windows überhört den direkten Befehl aus einer SSH-Sitzung: Es braucht eine Aufgabe in der Aufgabenplanung, die hier gestartet wird.", "Runs over SSH when the computer was woken for a connection and that has ended. Windows ignores the direct command from an SSH session: it takes a task in the Task Scheduler, which is started here.")
                            : tr("Läuft per SSH, wenn der Rechner für eine Verbindung geweckt wurde und sie zu Ende ist. Die App fragt vorher.", "Runs over SSH when the computer was woken for a connection and that has ended. The app asks first."))
                    }
                }

                TresorEntry(name: $host.vaultItem)

                Section(tr("Notizen", "Notes")) {
                    TextField(tr("Standort, Ansprechpartner, Besonderheiten …", "Location, contact person, special features …"), text: $host.notes, axis: .vertical)
                        .lineLimit(3...8)
                }
            }
            .onAppear {
                // Shown filled in, not as a grey hint: the standard ports.
                if host.rdp && host.rdpPort == 0 { host.rdpPort = 3389 }
                if host.vnc && host.vncPort == 0 { host.vncPort = 5900 }
            }
            .navigationTitle(host.id == 0 ? tr("Neuer Host", "New host") : tr("Host bearbeiten", "Edit host"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Abbrechen", "Cancel")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Speichern", "Save")) {
                        if let t = host.trouble {
                            trouble = t
                            return
                        }
                        host.web.removeAll { $0.url.trimmingCharacters(in: .whitespaces).isEmpty }
                        app.upsert(host)
                        dismiss()
                    }
                    .disabled(!canSave)
                }
            }
            .alert(tr("So lässt sich der Host nicht speichern", "The host cannot be saved like this"), isPresented: Binding(get: { trouble != nil }, set: { if !$0 { trouble = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(trouble ?? "")
            }
        }
    }

    private func portRow(_ name: String, _ value: Binding<Int>, _ standard: Int) -> some View {
        HStack {
            Text(name)
            Spacer()
            TextField("\(standard)", value: Binding(
                get: { value.wrappedValue == 0 ? nil : value.wrappedValue },
                set: { value.wrappedValue = $0 ?? 0 }
            ), format: .number.grouping(.never))
                .keyboardType(.numberPad)
                .multilineTextAlignment(.trailing)
                .frame(width: 90)
        }
    }

    private func addPage(_ t: (String, String, String, String, Bool)) {
        let addr = host.address.trimmingCharacters(in: .whitespaces)
        let machine = addr.isEmpty ? "adresse" : addr
        var page = WebLogin()
        page.label = t.0.hasPrefix("Eigene") ? "" : t.0
        page.url = t.2.isEmpty ? "\(t.1)://\(machine)" : "\(t.1)://\(machine):\(t.2)"
        page.username = t.3
        page.fill = true
        page.selfSigned = t.4
        host.web.append(page)
    }
}
