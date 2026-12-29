import Foundation

// What the sync merges and how – the same rules as the Windows/Mac app (src/sync.rs):
// three ways with the last synced state ("base"). Kept free of the app's screens so
// the test harness (werkzeuge/zeiger-harness) can run it.

/// What is synced (settings stay per device).
struct Snapshot: Codable, Equatable {
    var hosts: [Host] = []
    var snippets: [Snippet] = []
    var forwards: [Forward] = []
    var history: [HistoryEntry] = []
    /// When the history was last cleared, on any device (schema 5). Optional, so a
    /// base saved by an earlier build still reads.
    var historyCleared: UInt64? = nil
    /// The Windows/Mac app's workspaces (schema 6); optional for the same reason.
    var workspaces: [Workspace]? = nil
    /// Optional, so a base saved by an earlier build still reads.
    var rustdeskServer: [String: String]? = nil
    /// Marks on SSH keys (schema 8); optional for the same reason.
    var keyMarks: [KeyMark]? = nil

    init() {}

    init(_ v: Vault) {
        hosts = v.hosts
        snippets = v.snippets
        forwards = v.forwards
        history = v.history
        historyCleared = v.historyCleared == 0 ? nil : v.historyCleared
        workspaces = v.workspaces.isEmpty ? nil : v.workspaces
        rustdeskServer = v.rustdeskServer.isEmpty ? nil : v.rustdeskServer
        keyMarks = v.keyMarks.isEmpty ? nil : v.keyMarks
    }

    func apply(to v: inout Vault) {
        v.rustdeskServer = rustdeskServer ?? [:]
        v.keyMarks = keyMarks ?? []
        v.hosts = hosts
        v.snippets = snippets
        v.forwards = forwards
        v.history = history
        v.historyCleared = historyCleared ?? 0
        v.workspaces = workspaces ?? []
        let maxId = (hosts.map(\.id) + snippets.map(\.id) + forwards.map(\.id) + (workspaces ?? []).map(\.id)).max() ?? 0
        v.nextId = max(v.nextId, maxId)
    }

    /// Gives hosts their new ids – their own and wherever something points at them
    /// (both sides of a workspace, a port forwarding). All at once: 10 → 20 and
    /// 20 → 30 in one go leaves no host standing where another one was.
    mutating func moveHosts(_ moves: [UInt64: UInt64]) {
        if moves.isEmpty { return }
        for i in hosts.indices { hosts[i].id = moves[hosts[i].id] ?? hosts[i].id }
        for i in forwards.indices { forwards[i].hostId = moves[forwards[i].hostId] ?? forwards[i].hostId }
        guard var ws = workspaces else { return }
        for i in ws.indices {
            ws[i].left.hostId = moves[ws[i].left.hostId] ?? ws[i].left.hostId
            ws[i].right.hostId = moves[ws[i].right.hostId] ?? ws[i].right.hostId
        }
        workspaces = ws
    }
}

protocol SyncItem: Equatable, Codable {
    /// What kind of entry it is, as a conflict names it (`SyncConflict.what`).
    static var what: String { get }
    var id: UInt64 { get set }
    var naturalKey: String { get }
    /// How the person knows it.
    var title: String { get }
}

extension Host: SyncItem {
    static var what: String { "host" }
    var naturalKey: String { "\(address.lowercased())|\(username)|\(port)" }
    var title: String { label.trimmingCharacters(in: .whitespaces).isEmpty ? address : label }
}

extension Snippet: SyncItem {
    static var what: String { "snippet" }
    var naturalKey: String { "\(name)|\(command)" }
    var title: String { name }
}

extension Workspace: SyncItem {
    static var what: String { "workspace" }
    var naturalKey: String { "\(name)|\(left.hostId):\(left.kind)|\(right.hostId):\(right.kind)" }
    var title: String { name }
}

extension Forward: SyncItem {
    static var what: String { "forward" }
    var naturalKey: String { "\(label)|\(bindPort)" }
    var title: String { label }
}

/// One field of one entry that two devices changed differently since they last
/// synced. The shared version stands; this is the note of what stood here.
struct SyncConflict: Codable, Equatable, Identifiable {
    var id = UUID()
    var time: UInt64 = 0
    /// "host", "snippet", "forward" or "workspace".
    var what = ""
    var title = ""
    /// The field as the file names it ("group", "address2").
    var field = ""
    /// What stands now and what stood here. Empty for passwords, notes, commands and
    /// anything longer than a line: those are named, never copied.
    var kept = ""
    var dropped = ""

    /// "Host „pve“: Gruppe".
    var headline: String {
        let kind: String
        switch what {
        case "host": kind = "Host"
        case "snippet": kind = "Snippet"
        case "forward": kind = tr("Portweiterleitung", "Port forwarding")
        case "workspace": kind = tr("Arbeitsbereich", "Workspace")
        default: kind = what
        }
        return tr("\(kind) „\(title)“: \(SyncConflict.fieldName(field))", "\(kind) “\(title)”: \(SyncConflict.fieldName(field))")
    }

    /// "übernommen „Server“, hier stand „Labor“" – or only that it differed.
    var detail: String {
        if kept.isEmpty && dropped.isEmpty {
            return tr("auf zwei Geräten unterschiedlich geändert; es gilt der Stand vom gemeinsamen Speicherort", "changed differently on two devices; the version from the shared storage location applies")
        }
        func quoted(_ s: String) -> String { s.isEmpty ? tr("nichts", "nothing") : tr("„\(s)“", "“\(s)”") }
        return tr("übernommen \(quoted(kept)), hier stand \(quoted(dropped))", "took \(quoted(kept)), here it was \(quoted(dropped))")
    }

    /// A field's name as the editor shows it.
    static func fieldName(_ key: String) -> String {
        names[key] ?? key
    }

    private static var names: [String: String] { [
        "label": "Name", "name": "Name", "address": tr("Adresse", "Address"), "address2": tr("Zweite Adresse", "Second address"), "port": "Port",
        "username": tr("Benutzer", "User"), "identity_file": tr("SSH-Schlüssel", "SSH key"), "group": tr("Gruppe", "Group"), "tags": "Tags", "color": tr("Farbe", "Color"),
        "startup_command": tr("Startbefehl", "Startup command"), "agent_forwarding": tr("Agent-Weiterleitung", "Agent forwarding"), "jump_host": tr("Sprung-Host", "Jump host"),
        "ssh": "SSH", "powershell": "PowerShell", "rdp": tr("Remotedesktop", "Remote Desktop"), "rdp_port": tr("RDP-Port", "RDP port"),
        "windows_user": tr("Windows-Benutzer", "Windows user"), "rustdesk": "RustDesk", "rustdesk_id": "RustDesk-ID",
        "password": tr("Kennwort", "Password"), "windows_password": tr("Windows-Kennwort", "Windows password"), "rustdesk_password": tr("RustDesk-Kennwort", "RustDesk password"),
        "teamviewer": "TeamViewer", "teamviewer_id": tr("TeamViewer-ID", "TeamViewer ID"), "teamviewer_password": tr("TeamViewer-Kennwort", "TeamViewer password"),
        "teamviewer_link": tr("TeamViewer-Sitzungslink", "TeamViewer session link"),
        "sleep_command": tr("Befehl zum Schlafenlegen", "Sleep command"), "vault_item": tr("Vaultwarden-Eintrag", "Vaultwarden entry"),
        "rdp_share": tr("Freigaben für Remotedesktop", "What Remote Desktop may use"), "vnc_clipboard": tr("VNC-Zwischenablage", "VNC clipboard"),
        "vnc": "VNC", "vnc_port": tr("VNC-Port", "VNC port"), "vnc_user": tr("VNC-Benutzer", "VNC user"),
        "vnc_password": tr("VNC-Kennwort", "VNC password"), "vnc_view_only": tr("VNC nur ansehen", "VNC view only"), "vnc_scaling": tr("VNC-Skalierung", "VNC scaling"),
        "web": tr("Webseiten", "Web pages"), "notes": tr("Notizen", "Notes"), "favorite": tr("Favorit", "Favorite"), "kind": tr("Art", "Type"), "mac": tr("MAC-Adresse", "MAC address"),
        "smb": tr("Dateifreigabe", "File share"), "smb_share": tr("Freigabe", "Share"), "command": tr("Befehl", "Command"), "host_id": "Host",
        "bind_port": tr("Lokaler Port", "Local port"), "dest_host": tr("Zielrechner", "Destination computer"), "dest_port": tr("Zielport", "Destination port"),
        "left": tr("linke Seite", "left side"), "right": tr("rechte Seite", "right side"),
    ] }
}

/// A merge and what it did besides.
struct SyncMerged {
    var snapshot = Snapshot()
    /// This device's host id → the id the same host has from now on.
    var moves: [UInt64: UInt64] = [:]
    var conflicts: [SyncConflict] = []
}

extension Snapshot {
    /// See `WebPages.number`.
    mutating func numberWebPages() {
        var ws = workspaces ?? []
        WebPages.number(hosts: &hosts, workspaces: &ws)
        if workspaces != nil { workspaces = ws }
    }

    /// An app before schema 9 drops the number of each web page and the number a
    /// workspace names its page by. Both are taken from this device's copy – a page is
    /// the one here with the same address and label; of the rest, the only one left
    /// with that address, then the only one left with that label (the older app
    /// renamed it or gave it another address). A side of a workspace gets its number
    /// back if the older app left that side as it is here. (`keep_v9_fields` in the
    /// Windows/Mac app.)
    mutating func keepV9Fields(from local: Snapshot) {
        for i in hosts.indices {
            guard let mine = local.hosts.first(where: { $0.id == hosts[i].id }) else { continue }
            var free = mine.web.filter { m in m.id != 0 && !hosts[i].web.contains { $0.id == m.id } }
            // The same address and label: that page – of several alike, in their order.
            for k in hosts[i].web.indices where hosts[i].web[k].id == 0 {
                let w = hosts[i].web[k]
                if let f = free.firstIndex(where: { $0.url == w.url && $0.label == w.label }) {
                    hosts[i].web[k].id = free.remove(at: f).id
                }
            }
            // Renamed or moved to another address by the older app: only if there is no doubt.
            let loose: [(WebLogin, WebLogin) -> Bool] = [{ $0.url == $1.url }, { $0.label == $1.label }]
            for fits in loose {
                for k in hosts[i].web.indices where hosts[i].web[k].id == 0 {
                    let w = hosts[i].web[k]
                    let here = hosts[i].web.filter { $0.id == 0 && fits($0, w) }.count
                    let there = free.indices.filter { fits(w, free[$0]) }
                    if here == 1 && there.count == 1 {
                        hosts[i].web[k].id = free.remove(at: there[0]).id
                    }
                }
            }
        }
        guard var ws = workspaces else { return }
        for i in ws.indices {
            guard let mine = (local.workspaces ?? []).first(where: { $0.id == ws[i].id }) else { continue }
            for side in [\Workspace.left, \Workspace.right] {
                let pane = ws[i][keyPath: side]
                let old = mine[keyPath: side]
                if pane.webId == nil, old.webId != nil, pane.hostId == old.hostId, pane.kind == old.kind, pane.webUrl == old.webUrl, pane.webLabel == old.webLabel {
                    ws[i][keyPath: side].webId = old.webId
                }
            }
        }
        workspaces = ws
    }

    /// An app before schema 11 drops what a Remote Desktop session may use and the way of
    /// the VNC clipboard: both stay as they are here, or a host would share everything again.
    mutating func keepV11Fields(from local: Snapshot) {
        for i in hosts.indices where !hosts[i].hasV11Fields {
            if let mine = local.hosts.first(where: { $0.id == hosts[i].id }) { hosts[i].takeV11Fields(from: mine) }
        }
    }
}

enum SyncMerge {
    /// Three-way merge of one list; remote order first, then what is new here.
    static func list<T: SyncItem>(base: [T]?, local: [T], remote: [T], freshId: () -> UInt64, conflicts: inout [SyncConflict]) -> [T] {
        var local = local
        if base == nil {
            // Before the first sync the same entry on both sides counts once.
            let remoteKeys = Set(remote.map(\.naturalKey))
            local = local.filter { !remoteKeys.contains($0.naturalKey) }
        }
        let b = Dictionary((base ?? []).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let l = Dictionary(local.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let remoteIds = Set(remote.map(\.id))
        var out: [T] = []
        var renumber: [T] = []
        for r in remote {
            switch (b[r.id], l[r.id]) {
            case let (bi?, li?):
                // Whoever changed it wins; both changed → field by field.
                if li == bi || li == r {
                    out.append(r)
                } else if r == bi {
                    out.append(li)
                } else {
                    out.append(fields(base: bi, local: li, remote: r, conflicts: &conflicts))
                }
            case let (bi?, nil):
                // Deleted here: gone, unless it was changed there meanwhile.
                if r != bi { out.append(r) }
            case let (nil, li?):
                // New on both sides with the same id: keep both.
                out.append(r)
                if li != r { renumber.append(li) }
            case (nil, nil):
                out.append(r)
            }
        }
        for li in local where !remoteIds.contains(li.id) {
            if let bi = b[li.id] {
                // Deleted there: gone, unless it was changed here meanwhile.
                if li != bi { out.append(li) }
            } else {
                out.append(li)
            }
        }
        for var x in renumber {
            x.id = freshId()
            out.append(x)
        }
        return out
    }

    /// A value as a conflict may show it: one short line, and nothing that is a
    /// secret or could carry one.
    private static func shown(_ key: String, _ v: Any?) -> String? {
        if key.contains("password") || ["teamviewer_link", "notes", "command", "startup_command", "sleep_command"].contains(key) { return nil }
        let text: String
        switch v {
        case nil, is NSNull: text = ""
        case let s as String: text = s
        case let n as NSNumber: text = CFGetTypeID(n) == CFBooleanGetTypeID() ? (n.boolValue ? tr("an", "on") : tr("aus", "off")) : n.stringValue
        default: return nil
        }
        return text.count <= 60 && !text.contains("\n") ? text : nil
    }

    /// The same entry changed on both sides: field by field. What only one side
    /// changed is taken from there. A field both changed differently keeps the shared
    /// version and is noted – except the two "last used" marks, where the later counts.
    static func fields<T: SyncItem>(base: T, local: T, remote: T, conflicts: inout [SyncConflict]) -> T {
        func dict(_ x: T) -> [String: Any]? {
            guard let d = try? JSONEncoder.snake.encode(x) else { return nil }
            return (try? JSONSerialization.jsonObject(with: d)) as? [String: Any]
        }
        func same(_ x: Any?, _ y: Any?) -> Bool {
            switch (x, y) {
            case (nil, nil): return true
            case let (x?, y?): return (x as AnyObject).isEqual(y)
            default: return false
            }
        }
        guard let b = dict(base), let l = dict(local), var out = dict(remote) else { return remote }
        for k in Set(b.keys).union(l.keys).union(out.keys).sorted() {
            let (bf, lf, rf) = (b[k], l[k], out[k])
            if same(lf, bf) || same(lf, rf) { continue }
            if same(rf, bf) {
                out[k] = lf
                continue
            }
            if k == "last_connected" || k == "last_ok" {
                let later = max((lf as? NSNumber)?.uint64Value ?? 0, (rf as? NSNumber)?.uint64Value ?? 0)
                out[k] = NSNumber(value: later)
                continue
            }
            var c = SyncConflict()
            c.time = UInt64(Date().timeIntervalSince1970)
            c.what = T.what
            c.title = remote.title
            c.field = k
            if let kept = shown(k, rf), let dropped = shown(k, lf) {
                c.kept = kept
                c.dropped = dropped
            }
            conflicts.append(c)
        }
        guard let d = try? JSONSerialization.data(withJSONObject: out),
              let merged = try? JSONDecoder.snake.decode(T.self, from: d) else { return remote }
        return merged
    }

    /// Both histories in one, newest first. Entries from before `cleared` ("Verlauf
    /// leeren" on any device) stay out, whichever side still carries them.
    static func history(local: [HistoryEntry], remote: [HistoryEntry], cleared: UInt64 = 0) -> [HistoryEntry] {
        var seen = Set<String>()
        var all: [HistoryEntry] = []
        for e in remote + local where e.time > cleared && seen.insert("\(e.time)|\(e.hostLabel)|\(e.target)|\(e.kind)").inserted {
            all.append(e)
        }
        all.sort { $0.time > $1.time }
        return Array(all.prefix(200))
    }

    /// Which of this device's hosts carry another id once merged. Before the first
    /// sync a host that the shared storage has too (same address, user and port) takes
    /// the id it has there. A host that is new here and whose id means a different
    /// host there gets a fresh one. Without this the host itself was sorted out
    /// correctly, but workspaces and port forwardings here kept pointing at the old id.
    static func hostMoves(base: Snapshot?, local: Snapshot, remote: Snapshot, freshId: () -> UInt64) -> [UInt64: UInt64] {
        let known = Set((base?.hosts ?? []).map(\.id))
        let there = Dictionary(remote.hosts.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        // The first of several with the same key, as `list` lists them.
        let twins: [String: UInt64] = base == nil
            ? Dictionary(remote.hosts.map { ($0.naturalKey, $0.id) }, uniquingKeysWith: { a, _ in a })
            : [:]
        var moves: [UInt64: UInt64] = [:]
        for l in local.hosts where !known.contains(l.id) {
            if let id = twins[l.naturalKey] {
                if id != l.id { moves[l.id] = id }
            } else if let r = there[l.id], r != l {
                moves[l.id] = freshId()
            }
        }
        return moves
    }

    static func merge(base: Snapshot?, local: Snapshot, remote: Snapshot) -> Snapshot {
        mergeAll(base: base, local: local, remote: remote).snapshot
    }

    static func mergeAll(base: Snapshot?, local: Snapshot, remote: Snapshot) -> SyncMerged {
        var scratch = Vault()
        var counter: UInt64 = 0
        let fresh: () -> UInt64 = {
            counter += 1
            return scratch.newId() + counter
        }
        // First this device's hosts get the ids they will have, and everything here
        // that points at them follows. Then the lists are merged as usual.
        var result = SyncMerged()
        result.moves = hostMoves(base: base, local: local, remote: remote, freshId: fresh)
        var local = local
        local.moveHosts(result.moves)
        // A base from before schema 9 has no numbers for the web pages. It gets the
        // ones every device works out for itself, so numbering alone doesn't count as
        // a change here (and then clash with a real change from another device).
        let unnumbered: Set<UInt64>? = base.map { b in Set(b.hosts.filter { $0.web.contains { $0.id == 0 } }.map(\.id)) }
        let base: Snapshot? = base.map { b in
            var b = b
            b.numberWebPages()
            return b
        }
        var conflicts: [SyncConflict] = []
        var out = Snapshot()
        out.hosts = list(base: base?.hosts, local: local.hosts, remote: remote.hosts, freshId: fresh, conflicts: &conflicts)
        out.snippets = list(base: base?.snippets, local: local.snippets, remote: remote.snippets, freshId: fresh, conflicts: &conflicts)
        out.forwards = list(base: base?.forwards, local: local.forwards, remote: remote.forwards, freshId: fresh, conflicts: &conflicts)
        let ws = list(base: base.map { $0.workspaces ?? [] }, local: local.workspaces ?? [], remote: remote.workspaces ?? [], freshId: fresh, conflicts: &conflicts)
        out.workspaces = ws.isEmpty ? nil : ws
        // The latest clearing counts. An older app doesn't write the mark (it reads as
        // 0), so the one known here stays in force and its old entries are dropped again.
        let cleared = max(local.historyCleared ?? 0, remote.historyCleared ?? 0)
        out.history = history(local: local.history, remote: remote.history, cleared: cleared)
        out.historyCleared = cleared == 0 ? nil : cleared
        // Changed here since the last sync: ours; otherwise the other devices'.
        if let base {
            out.rustdeskServer = local.rustdeskServer == base.rustdeskServer ? remote.rustdeskServer : local.rustdeskServer
        } else {
            out.rustdeskServer = remote.rustdeskServer ?? local.rustdeskServer
        }
        // Every mark any device knows. A device that doesn't carry one (an older app
        // dropped it, or it was offline since) doesn't take it back that way.
        let marks = KeyMarks.merge(local.keyMarks ?? [], remote.keyMarks ?? [])
        out.keyMarks = marks.isEmpty ? nil : marks
        // Web pages that came without a number get one. A workspace whose page number
        // is not among its host's pages any more: was the host numbered on two devices
        // apart (no common state yet, or one from before schema 9), the side is looked
        // up once more the old way, by address and label. Otherwise the page was
        // deleted, and the side says so instead of showing another one.
        out.numberWebPages()
        if var ws = out.workspaces {
            for i in ws.indices {
                for side in [\Workspace.left, \Workspace.right] {
                    let pane = ws[i][keyPath: side]
                    guard pane.webId != nil, let h = out.hosts.first(where: { $0.id == pane.hostId }), pane.webPage(in: h) == .gone else { continue }
                    let known = base?.hosts.contains { $0.id == pane.hostId } ?? false
                    if unnumbered?.contains(pane.hostId) ?? true || !known {
                        ws[i][keyPath: side].webId = nil
                    }
                }
            }
            out.workspaces = ws
            out.numberWebPages()
        }
        result.snapshot = out
        result.conflicts = conflicts
        return result
    }
}

/// "Adresse oder Zugangsschlüssel ändern" of a registered device.
enum SyncAccess {
    /// Why a new address is not taken; nil if it is the same shared place. `opens`: the
    /// data there opens with this device's sync password (nil: no password at hand).
    /// An empty or foreign server would make this device write its copy over whatever
    /// comes later – or hand its data to the wrong place.
    static func refusal(hasData: Bool, opens: Bool?, syncedBefore: Bool) -> String? {
        if !hasData {
            return syncedBefore ? tr("Unter dieser Adresse liegt noch kein gemeinsamer Stand – das ist ein anderer, leerer Server. Nichts geändert.", "There is no shared state at this address yet – this is a different, empty server. Nothing was changed.") : nil
        }
        if opens == false {
            return tr("Die Daten unter dieser Adresse lassen sich mit dem Sync-Passwort dieses Geräts nicht öffnen – das ist nicht derselbe Speicherort. Nichts geändert.", "The data at this address cannot be opened with this device's sync password – this is not the same storage location. Nothing changed.")
        }
        return nil
    }
}
