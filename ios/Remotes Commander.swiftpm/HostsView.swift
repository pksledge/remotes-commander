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
        case .rdp: return "Remotedesktop"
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

    var color: Color {
        switch self {
        case .ssh: return Theme.accent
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
        case .rdp: return "Remotedesktop"
        case .rustdesk: return "RustDesk"
        case .teamviewer: return "TeamViewer"
        case .vnc: return "Bildschirmfreigabe (VNC)"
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

    /// The picture of the host's file share (which is not one of the ways).
    static let shareSymbol = "externaldrive.connected.to.line.below"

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
        case .all: return "Alle"
        case .favorites: return "Favoriten"
        case .recent: return "Zuletzt"
        case .duplicates: return "Mehrfach eingetragen"
        case .group(let g): return g
        case .way(let w): return w.name
        }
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
    @State private var checkingAll: CheckAllTarget?
    @State private var rustdesk: RustDeskTarget?
    @State private var rdp: RdpTarget?
    @State private var editingWorkspace: Workspace?
    @State private var deletingWorkspace: Workspace?
    @State private var filter: HostFilter = .all
    @State private var notice: String?
    /// The host "Aufwecken" was chosen for (WakeRelay.swift takes it from there).
    @State private var wakeTarget: Host?

    var body: some View {
        NavigationStack(path: $path) {
            List {
                Section {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(filters, id: \.self) { f in
                                FilterChip(filter: f, count: f == .duplicates ? duplicateHosts.count : app.vault.hosts.filter { f.keeps($0) }.count, on: filter == f) { filter = f }
                            }
                        }
                        .padding(.vertical, 2)
                    }
                    .listRowInsets(EdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 0))
                    .listRowBackground(Color.clear)
                }

                if !app.sessions.isEmpty {
                    Section("Offene Sitzungen") {
                        ForEach(app.sessions) { s in
                            NavigationLink(value: HostRoute.session(s.id)) {
                                SessionRow(session: s)
                            }
                            .swipeActions {
                                Button("Schließen", role: .destructive) { app.closeSession(s.id) }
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
                            Text("Noch keine Hosts").font(.headline)
                            Text("Legen Sie oben rechts einen Host an – oder richten Sie unter „Sync“ die Synchronisierung ein, dann kommen die Hosts vom PC.")
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 6)
                    }
                } else if groups.isEmpty {
                    Section {
                        if quickTarget != nil {
                            Button { quickConnect() } label: {
                                Label("Per SSH verbinden mit \(search.trimmingCharacters(in: .whitespaces))", systemImage: "terminal")
                            }
                        } else {
                            Text("Keine Treffer").foregroundStyle(.secondary)
                        }
                    }
                }

                ForEach(groups, id: \.0) { group, hosts in
                    Section {
                        ForEach(hosts) { h in
                            HostRow(host: h, open: { way, index in open(h, way, index) }, tap: { path.append(.host(h.id)) }, wake: { wakeTarget = h })
                                .swipeActions(edge: .leading) {
                                    Button(h.favorite ? "Kein Favorit" : "Favorit") { toggleFavorite(h) }.tint(Theme.warn)
                                }
                                .swipeActions(edge: .trailing) {
                                    Button("Löschen", role: .destructive) { app.deleteHost(h.id) }
                                    Button("Bearbeiten") { editing = h }.tint(.blue)
                                }
                                .contextMenu {
                                    ForEach(h.ways) { w in
                                        if w == .web {
                                            ForEach(Array(h.web.enumerated()), id: \.offset) { i, page in
                                                Button("Web: \(page.displayName)", systemImage: w.symbol) { open(h, .web, i) }
                                            }
                                        } else if w != .powershell {
                                            Button("\(w.name) öffnen", systemImage: w.symbol) { open(h, w, 0) }
                                        }
                                    }
                                    if h.ssh {
                                        Button("Dateien", systemImage: "folder") { openFiles(h, share: false) }
                                    }
                                    if h.smb {
                                        Button("Dateifreigabe", systemImage: Host.shareSymbol) { openFiles(h, share: true) }
                                    }
                                    if WakePlan.macHex(h.mac) != nil {
                                        Button("Aufwecken (Wake-on-LAN)", systemImage: "power") { wakeTarget = h }
                                    }
                                    Button(h.favorite ? "Aus den Favoriten nehmen" : "Zu den Favoriten", systemImage: "star") { toggleFavorite(h) }
                                    Button("Bearbeiten", systemImage: "pencil") { editing = h }
                                    Button("Duplizieren", systemImage: "plus.square.on.square") { duplicate(h) }
                                    Button("Löschen", systemImage: "trash", role: .destructive) { app.deleteHost(h.id) }
                                }
                        }
                    } header: {
                        if !group.isEmpty {
                            Text("// \(group.lowercased())").font(.system(.caption, design: .monospaced)).textCase(nil)
                        }
                    }
                }
            }
            .searchable(text: $search, prompt: "Suchen – oder benutzer@adresse")
            .onSubmit(of: .search) { if groups.isEmpty { quickConnect() } }
            .navigationTitle("Hosts")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        checkingAll = CheckAllTarget(hosts: groups.flatMap(\.1))
                    } label: {
                        Label("Alle prüfen", systemImage: "stethoscope")
                    }
                    .disabled(groups.isEmpty)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        var h = Host()
                        h.color = Int(app.vault.nextId + 1) % Theme.hostColors.count
                        if case .group(let g) = filter { h.group = g }
                        editing = h
                    } label: {
                        Label("Neuer Host", systemImage: "plus")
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
                // "--vorschau-rustdesk <peer> <rendezvous> [key]": the RustDesk screen.
                let args = ProcessInfo.processInfo.arguments
                if let i = args.firstIndex(of: "--vorschau-rustdesk"), args.indices.contains(i + 2) {
                    try? await Task.sleep(for: .milliseconds(800))
                    var server = ["custom-rendezvous-server": args[i + 2]]
                    if args.indices.contains(i + 3), !args[i + 3].hasPrefix("--") { server["key"] = args[i + 3] }
                    rustdesk = RustDeskTarget(title: "Vorschau · RustDesk", peer: args[i + 1], password: "", server: server)
                }
                // "--vorschau-muster <breite> <höhe> <bilder/s>": the RustDesk screen with a moving
                // test pattern instead of a peer, to see how the display keeps up.
                if let i = args.firstIndex(of: "--vorschau-muster"), args.indices.contains(i + 3),
                   let w = Int(args[i + 1]), let h = Int(args[i + 2]), let fps = Int(args[i + 3]) {
                    try? await Task.sleep(for: .milliseconds(800))
                    rustdesk = RustDeskTarget(title: "Vorschau · Muster", peer: "muster", password: "", server: [:], pattern: (w, h, fps))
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
                    rdp = RdpTarget(title: "Vorschau · Remotedesktop", host: args[i + 1], port: Int(args[i + 2]) ?? 3389, user: args[i + 3], password: secret, domain: "")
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
            .wakeFlow($wakeTarget)
            .alert("Hinweis", isPresented: Binding(get: { notice != nil }, set: { if !$0 { notice = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(notice ?? "")
            }
            .alert("TeamViewer ist auf diesem Gerät nicht installiert",
                   isPresented: Binding(get: { teamviewerMissing != nil }, set: { if !$0 { teamviewerMissing = nil } }),
                   presenting: teamviewerMissing) { h in
                if let link = Host.teamviewerSessionLink(h.teamviewerLink) {
                    Button("Sitzungslink im Browser öffnen") { openURL(link) }
                }
                Button("TeamViewer Web öffnen") {
                    let id = h.teamviewerId.filter { $0.isNumber }
                    if !id.isEmpty { UIPasteboard.general.string = id }
                    var page = WebLogin()
                    page.label = "TeamViewer Web"
                    page.url = "https://web.teamviewer.com"
                    let target = WebTarget(title: "\(h.displayName) · TeamViewer Web", login: page)
                    // After the alert is gone: two presentations at once would drop one.
                    DispatchQueue.main.async { web = target }
                }
                Button("Abbrechen", role: .cancel) {}
            } message: { h in
                Text(h.teamviewerId.filter { $0.isNumber }.isEmpty
                     ? "TeamViewer Web öffnet sich in der App. Dort mit dem TeamViewer-Konto anmelden."
                     : "TeamViewer Web öffnet sich in der App. Dort mit dem TeamViewer-Konto anmelden; die TeamViewer-ID liegt dann in der Zwischenablage.")
            }
            .navigationDestination(for: HostRoute.self) { route in
                switch route {
                case .session(let id):
                    if let s = app.session(id) {
                        TerminalScreen(session: s)
                    } else {
                        Text("Diese Sitzung ist geschlossen.").foregroundStyle(.secondary)
                    }
                case .host(let id):
                    if let h = app.vault.host(id) {
                        HostDetail(host: h, open: { way, index in open(h, way, index) }, files: { openFiles(h, share: false) },
                                   share: { openFiles(h, share: true) }, check: { checking = h }, edit: { editing = h }, favorite: { toggleFavorite(h) })
                    } else {
                        Text("Diesen Host gibt es nicht mehr.").foregroundStyle(.secondary)
                    }
                }
            }
        }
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
        if !loose.isEmpty { out.append((out.isEmpty ? "" : "ohne gruppe", loose)) }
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
                routeNote = "\(h.displayName): \(h.address) antwortet nicht – verbunden wird über die zweite Adresse \(r.host.address)"
            }
            go(r.host)
        }
    }

    private func openFiles(_ h: Host, share: Bool) {
        routed(h, share ? .smb : .ssh) { files = share ? FilesTarget(host: $0, kind: .smb) : FilesTarget(host: $0) }
    }

    private func open(_ h: Host, _ way: Way, _ index: Int) {
        if way == .vnc, !h.address2.trimmingCharacters(in: .whitespaces).isEmpty {
            // The way is chosen first; then this runs again with the host as it is reached.
            routed(h, .vnc) { r in
                var one = r
                one.address2 = ""
                open(one, .vnc, index)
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
                notice = "Die Adresse der Weboberfläche fehlt (Host bearbeiten › Web)."
                return
            }
            app.noteConnection(h, target: page.origin, kind: "Web")
            web = WebTarget(title: "\(h.displayName) · \(page.displayName)", login: page)
        case .vnc:
            // Built in: the Mac's Screen Sharing and other VNC servers, no other app needed.
            let typed = h.address.trimmingCharacters(in: .whitespaces)
            let addr = SSHConfig.resolve(typed, in: app.sshConfig).hostName ?? typed
            guard !addr.isEmpty else {
                notice = "Für VNC fehlt die Adresse am Host."
                return
            }
            app.noteConnection(h, target: addr, kind: "VNC")
            vncTarget = VNCTarget(title: "\(h.displayName) · VNC", host: addr, port: h.vncPort == 0 ? 5900 : h.vncPort,
                                  user: h.vncUser, password: h.vncPassword, viewOnly: h.vncViewOnly)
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
            notice = "PowerShell-Fernzugriff gibt es nur am PC und am Mac."
        default:
            // TeamViewer's second row: the stored session link. It is an https address, so
            // it opens in TeamViewer where that is installed and in the browser otherwise.
            if way == .teamviewer, index == 1 {
                guard let link = Host.teamviewerSessionLink(h.teamviewerLink) else {
                    notice = "Der Sitzungslink ist kein https-Link von teamviewer.com (Host bearbeiten › TeamViewer)."
                    return
                }
                app.noteConnection(h, target: "Sitzungslink", kind: way.name)
                openURL(link)
                return
            }
            guard let url = h.link(for: way, sshConfig: app.sshConfig) else {
                notice = way == .teamviewer
                    ? "Für TeamViewer fehlt die ID oder ein Sitzungslink (Host bearbeiten › TeamViewer)."
                    : "Für \(way.name) fehlt eine Angabe am Host."
                return
            }
            // The history never shows the session link itself: it can carry a token.
            let byLink = way == .teamviewer && url.scheme?.lowercased() == "https"
            app.noteConnection(h, target: byLink ? "Sitzungslink" : h.address, kind: way.name)
            openURL(url) { ok in
                guard !ok else { return }
                if way == .teamviewer {
                    teamviewerMissing = h
                } else {
                    notice = "Dafür ist auf diesem Gerät keine App installiert, die \(way.name) öffnet."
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
        copy.label = "\(h.displayName) Kopie"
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
        return h
    }

    private func quickConnect() {
        guard let h = quickTarget else { return }
        search = ""
        let s = app.openSession(for: h)
        path.append(.session(s.id))
    }
}

struct FilterChip: View {
    let filter: HostFilter
    let count: Int
    let on: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if case .way(let w) = filter {
                    Circle().fill(w.color).frame(width: 7, height: 7)
                } else if filter == .favorites {
                    Image(systemName: "star.fill").font(.caption2).foregroundStyle(Theme.warn)
                } else if filter == .duplicates {
                    Image(systemName: "square.on.square").font(.caption2).foregroundStyle(Theme.warn)
                }
                Text(filter.title).font(.subheadline)
                Text("\(count)").font(.caption).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 7)
            .background(on ? Theme.accentSurface : Theme.surface, in: Capsule())
            .overlay(Capsule().stroke(on ? Theme.accent.opacity(0.6) : Theme.line, lineWidth: 1))
            .foregroundStyle(on ? Theme.accent : Color.primary)
        }
        .buttonStyle(.plain)
    }
}

/// A pictogram to tap: one way to the host, in its colour.
struct WayButton: View {
    let way: Way
    var size: CGFloat = 34
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: way.symbol)
                .font(.system(size: size * 0.44, weight: .medium))
                .foregroundStyle(way.color)
                .frame(width: size, height: size)
                .background(way.color.opacity(0.16), in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(way.name)
    }
}

struct HostRow: View {
    let host: Host
    let open: (Way, Int) -> Void
    let tap: () -> Void
    /// "Aufwecken": shown as a button when the host has a MAC address.
    var wake: (() -> Void)? = nil

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: host.kindSymbol)
                .font(.system(size: 17, weight: .medium))
                .foregroundStyle(Theme.hostColor(host.color))
                .frame(width: 40, height: 40)
                .background(Theme.hostColor(host.color).opacity(0.16), in: RoundedRectangle(cornerRadius: 9))
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Text(host.displayName).font(.body.weight(.medium)).lineLimit(1)
                    if host.favorite {
                        Image(systemName: "star.fill").font(.caption2).foregroundStyle(Theme.warn)
                    }
                }
                Text(host.subtitle)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            // One pictogram per way; a web host gets one per page (up to two here).
            HStack(spacing: 5) {
                if let wake, WakePlan.macHex(host.mac) != nil {
                    Button(action: wake) {
                        Image(systemName: "power")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Theme.warn)
                            .frame(width: 30, height: 30)
                            .background(Theme.warn.opacity(0.14), in: RoundedRectangle(cornerRadius: 7))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Aufwecken")
                }
                ForEach(host.ways.filter { $0 != .powershell }) { w in
                    if w == .web {
                        ForEach(Array(host.web.prefix(2).enumerated()), id: \.offset) { i, _ in
                            WayButton(way: .web) { open(.web, i) }
                        }
                    } else {
                        WayButton(way: w) { open(w, 0) }
                    }
                }
            }
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: tap)
        .padding(.vertical, 2)
    }
}

struct SessionRow: View {
    @ObservedObject var session: TerminalSession

    var body: some View {
        HStack {
            Circle()
                .fill(session.status == .connected ? Theme.accent : .gray)
                .frame(width: 8, height: 8)
            Text(session.title)
            Spacer()
        }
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
    @State private var waking: Host?

    var body: some View {
        List {
            Section {
                HStack(spacing: 14) {
                    Image(systemName: host.kindSymbol)
                        .font(.system(size: 22, weight: .medium))
                        .foregroundStyle(Theme.hostColor(host.color))
                        .frame(width: 52, height: 52)
                        .background(Theme.hostColor(host.color).opacity(0.16), in: RoundedRectangle(cornerRadius: 12))
                    VStack(alignment: .leading, spacing: 3) {
                        Text(host.displayName).font(.title3.weight(.semibold))
                        Text(host.subtitle).font(.system(.footnote, design: .monospaced)).foregroundStyle(.secondary)
                    }
                }
                .padding(.vertical, 4)
            }
            Section {
                if host.ways.isEmpty && !host.smb {
                    Text("Noch keine eingerichtet – unter „Bearbeiten“ einschalten.").foregroundStyle(.secondary)
                }
                ForEach(host.ways) { w in
                    if w == .web {
                        ForEach(Array(host.web.enumerated()), id: \.offset) { i, page in
                            ConnectionRow(way: .web, title: page.displayName, detail: page.origin + (page.fill ? "  ·  Anmeldung wird ausgefüllt" : "")) { open(.web, i) }
                        }
                    } else if w == .powershell {
                        ConnectionRow(way: w, title: w.name, detail: "nur am PC und am Mac", enabled: false) {}
                    } else {
                        ConnectionRow(way: w, title: w.name, detail: target(w)) { open(w, 0) }
                        if w == .teamviewer, !host.teamviewerId.filter({ $0.isNumber }).isEmpty, Host.teamviewerSessionLink(host.teamviewerLink) != nil {
                            ConnectionRow(symbol: "link", color: w.color, title: "TeamViewer-Sitzungslink", detail: "öffnet TeamViewer oder den Browser") { open(.teamviewer, 1) }
                        }
                        if w == .ssh {
                            ConnectionRow(symbol: "folder", color: w.color, title: "Dateien", detail: "SFTP · \(host.subtitle)", action: files)
                        }
                    }
                }
                if host.smb {
                    ConnectionRow(symbol: Host.shareSymbol, color: Theme.accent, title: "Dateifreigabe", detail: host.shareLink(host.address.trimmingCharacters(in: .whitespaces)), action: share)
                }
                if let mac = WakePlan.macHex(host.mac) {
                    ConnectionRow(symbol: "power", color: Theme.warn, title: "Aufwecken", detail: "Wake-on-LAN · \(WakePlan.pretty(mac))") { waking = host }
                }
            } header: {
                Text("// verbindungen").font(.system(.caption, design: .monospaced)).textCase(nil)
            }
            Section {
                if !host.group.isEmpty { LabeledContent("Gruppe", value: host.group) }
                if !host.tagList.isEmpty { LabeledContent("Tags", value: host.tagList.joined(separator: ", ")) }
                if !host.jumpHost.isEmpty { LabeledContent("Sprung-Host", value: host.jumpHost) }
                if !host.keyName.isEmpty && host.identityFile != "-" { LabeledContent("Schlüssel", value: host.keyName) }
                if !host.address2.trimmingCharacters(in: .whitespaces).isEmpty {
                    LabeledContent("Zweite Adresse", value: host.address2)
                }
                // A session that really stood, and the last try (which may have failed).
                if host.lastOk > 0 { LabeledContent("Letzte Sitzung", value: ago(host.lastOk)) }
                LabeledContent(host.lastOk > 0 ? "Letzter Versuch" : "Zuletzt", value: host.lastConnected > 0 ? ago(host.lastConnected) : "noch nie")
                if !host.address.trimmingCharacters(in: .whitespaces).isEmpty || !host.web.isEmpty {
                    Button { check() } label: { Label("Verbindung prüfen", systemImage: "stethoscope") }
                }
            } header: {
                Text("// angaben").font(.system(.caption, design: .monospaced)).textCase(nil)
            }
            if !host.notes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Section {
                    Text(host.notes)
                } header: {
                    Text("// notizen").font(.system(.caption, design: .monospaced)).textCase(nil)
                }
            }
        }
        .wakeFlow($waking)
        .navigationTitle(host.displayName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button(action: favorite) { Image(systemName: host.favorite ? "star.fill" : "star") }
                Button("Bearbeiten", action: edit)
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
            return id.isEmpty && Host.teamviewerSessionLink(host.teamviewerLink) != nil ? "Sitzungslink" : host.teamviewerId
        default: return ""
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
                Image(systemName: symbol)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(color)
                    .frame(width: 34, height: 34)
                    .background(color.opacity(0.16), in: RoundedRectangle(cornerRadius: 8))
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).foregroundStyle(Color.primary)
                    Text(detail).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
                if enabled {
                    Image(systemName: "chevron.right").font(.footnote).foregroundStyle(.tertiary)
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
        [("", "Standard (id_ed25519 / id_rsa)"), ("-", "Passwort beim Verbinden")]
            + app.keys.map { ($0.name, $0.name) }
    }

    private var canSave: Bool {
        !host.address.trimmingCharacters(in: .whitespaces).isEmpty || host.rustdesk || host.teamviewer || !host.web.isEmpty
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Allgemein") {
                    TextField("Bezeichnung", text: $host.label)
                    TextField("Adresse (IP, Name oder SSH-Alias)", text: $host.address)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    // Taken when the first one doesn't answer (away from home, say).
                    TextField("Zweite Adresse, z. B. Tailscale-Name (optional)", text: $host.address2)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Picker("Art", selection: $host.kind) {
                        ForEach(Self.kinds, id: \.0) { key, name in Text(name).tag(key) }
                    }
                    TextField("Gruppe", text: $host.group)
                    TextField("Tags, durch Komma getrennt", text: $host.tags)
                        .textInputAutocapitalization(.never)
                    Toggle("Favorit", isOn: $host.favorite)
                    HStack {
                        ForEach(0..<Theme.hostColors.count, id: \.self) { i in
                            Circle()
                                .fill(Theme.hostColor(i))
                                .frame(width: 24, height: 24)
                                .overlay(Circle().stroke(.white, lineWidth: host.color == i ? 2 : 0).padding(-3))
                                .onTapGesture { host.color = i }
                            if i < Theme.hostColors.count - 1 { Spacer(minLength: 0) }
                        }
                    }
                    .padding(.vertical, 4)
                }

                Section {
                    Toggle(isOn: $host.ssh) { Label("SSH", systemImage: Way.ssh.symbol) }
                    if host.ssh {
                        TextField("Benutzername", text: $host.username)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        portRow("Port", $host.port, 22)
                        Picker("Anmeldung", selection: $host.identityFile) {
                            ForEach(keyOptions, id: \.0) { value, label in
                                Text(label).tag(value)
                            }
                            if !host.identityFile.isEmpty && host.identityFile != "-"
                                && !keyOptions.contains(where: { $0.0 == host.identityFile }) {
                                Text("\(host.keyName) (vom PC)").tag(host.identityFile)
                            }
                        }
                        SecureField("Kennwort (nur ohne Schlüssel)", text: $host.password)
                        TextField("Nach Anmeldung ausführen (optional)", text: $host.startupCommand)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .font(.system(.body, design: .monospaced))
                    }
                }

                Section {
                    Toggle(isOn: $host.rdp) { Label("Remotedesktop", systemImage: Way.rdp.symbol) }
                        .onChange(of: host.rdp) { _, on in
                            if on && host.rdpPort == 0 { host.rdpPort = 3389 }
                        }
                    if host.rdp {
                        portRow("Port", $host.rdpPort, 3389)
                        TextField("Windows-Benutzer", text: $host.windowsUser)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Windows-Kennwort (optional)", text: $host.windowsPassword)
                    }
                } footer: {
                    if host.rdp { Text("Öffnet den Rechner in dieser App. Ohne Kennwort fragt die App beim Verbinden; ein Benutzer aus einer Domäne als DOMÄNE\\benutzer.") }
                }

                Section {
                    Toggle(isOn: $host.smb) { Label("Dateifreigabe (SMB)", systemImage: Host.shareSymbol) }
                    if host.smb {
                        TextField("Freigabe, z. B. Daten oder Daten/Bilder", text: $host.smbShare)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        TextField("Benutzer (leer = SSH-Benutzer)", text: $host.windowsUser)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Kennwort (leer = SSH-Kennwort)", text: $host.windowsPassword)
                    }
                } footer: {
                    if host.smb {
                        Text("Ohne Freigabe zeigt die App die Freigaben des Servers zur Auswahl. Benutzer und Kennwort sind dieselben wie bei Remotedesktop; ohne gespeichertes Kennwort fragt die App beim Öffnen.")
                    }
                }

                Section {
                    Toggle(isOn: $host.vnc) { Label("VNC / Bildschirmfreigabe", systemImage: Way.vnc.symbol) }
                        .onChange(of: host.vnc) { _, on in
                            if on && host.vncPort == 0 { host.vncPort = 5900 }
                        }
                    if host.vnc {
                        portRow("Port", $host.vncPort, 5900)
                        TextField("Benutzer (Mac)", text: $host.vncUser)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Kennwort", text: $host.vncPassword)
                    }
                } footer: {
                    if host.vnc { Text("Öffnet einen installierten VNC-Betrachter (vnc://).") }
                }

                Section {
                    Toggle(isOn: $host.rustdesk) { Label("RustDesk", systemImage: Way.rustdesk.symbol) }
                    if host.rustdesk {
                        TextField("RustDesk-ID (leer = Adresse)", text: $host.rustdeskId)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Kennwort", text: $host.rustdeskPassword)
                    }
                }

                Section {
                    Toggle(isOn: $host.teamviewer) { Label("TeamViewer", systemImage: Way.teamviewer.symbol) }
                    if host.teamviewer {
                        TextField("TeamViewer-ID", text: $host.teamviewerId)
                            .keyboardType(.numbersAndPunctuation)
                        SecureField("Kennwort", text: $host.teamviewerPassword)
                        TextField("Sitzungslink (optional)", text: $host.teamviewerLink)
                            .keyboardType(.URL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        if !host.teamviewerLink.trimmingCharacters(in: .whitespaces).isEmpty && Host.teamviewerSessionLink(host.teamviewerLink) == nil {
                            Text("Geöffnet werden nur https-Links von teamviewer.com.").font(.footnote).foregroundStyle(.red)
                        }
                    }
                }

                ForEach($host.web.indices, id: \.self) { i in
                    Section {
                        TextField("Name", text: $host.web[i].label)
                        TextField("Adresse, z. B. https://192.168.1.10:8006", text: $host.web[i].url)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .font(.system(.body, design: .monospaced))
                        TextField("Benutzer", text: $host.web[i].username)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Kennwort", text: $host.web[i].password)
                        Toggle("Anmeldung ausfüllen", isOn: $host.web[i].fill)
                        if host.web[i].fill {
                            Toggle("… und gleich anmelden", isOn: $host.web[i].submit)
                        }
                        Toggle("Eigenes Zertifikat annehmen", isOn: $host.web[i].selfSigned)
                        Button("Seite entfernen", role: .destructive) { host.web.remove(at: i) }
                    } header: {
                        Label("Web · Seite \(i + 1)", systemImage: Way.web.symbol)
                    }
                }

                Section {
                    Menu {
                        ForEach(Self.templates, id: \.0) { t in
                            Button(t.0) { addPage(t) }
                        }
                    } label: {
                        Label("Weboberfläche hinzufügen", systemImage: "plus.circle")
                    }
                } footer: {
                    Text("Die Anmeldung wird nur auf genau der gespeicherten Adresse eingetragen. Kennwörter liegen verschlüsselt im Tresor und werden Ende-zu-Ende verschlüsselt synchronisiert.")
                }

                Section {
                    TextField("MAC-Adresse, z. B. 00:11:22:33:44:55", text: $host.mac)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(.system(.body, design: .monospaced))
                    if !host.mac.trimmingCharacters(in: .whitespaces).isEmpty && WakePlan.macHex(host.mac) == nil {
                        Text("Keine MAC-Adresse lesbar – zwölf Hex-Ziffern, getrennt durch : oder -.").font(.footnote).foregroundStyle(Theme.warn)
                    }
                } header: {
                    Text("Aufwecken (Wake-on-LAN)")
                } footer: {
                        Text("Mit der MAC-Adresse lässt sich der Rechner aus dem Ruhezustand wecken – vom iPhone/iPad aus über einen Weckhost im Heimnetz per SSH, nur zu Hause (Einstellungen › Aufwecken).")
                }

                Section("Notizen") {
                    TextField("Standort, Ansprechpartner, Besonderheiten …", text: $host.notes, axis: .vertical)
                        .lineLimit(3...8)
                }
            }
            .onAppear {
                // Shown filled in, not as a grey hint: the standard ports.
                if host.rdp && host.rdpPort == 0 { host.rdpPort = 3389 }
                if host.vnc && host.vncPort == 0 { host.vncPort = 5900 }
            }
            .navigationTitle(host.id == 0 ? "Neuer Host" : "Host bearbeiten")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Abbrechen") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Speichern") {
                        host.web.removeAll { $0.url.trimmingCharacters(in: .whitespaces).isEmpty }
                        app.upsert(host)
                        dismiss()
                    }
                    .disabled(!canSave)
                }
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
