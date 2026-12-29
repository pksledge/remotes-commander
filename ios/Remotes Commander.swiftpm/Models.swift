import Foundation

// The same data as the Windows app (see EXPORT-FORMAT.md), so a backup moves
// between both without loss. JSON keys are snake_case; missing fields take defaults.

struct Host: Codable, Identifiable, Hashable {
    var id: UInt64 = 0
    var label = ""
    var address = ""
    var port = 22
    var username = ""
    var identityFile = ""
    var group = ""
    var tags = ""
    var color = 0
    var startupCommand = ""
    var lastConnected: UInt64 = 0
    // Fields the Windows/Mac app keeps for a host (other ways to connect, stored
    // passwords). The phone carries them along so a sync never loses them; it uses
    // `password` for SSH itself.
    var agentForwarding = false
    var jumpHost = ""
    var ssh = true
    var powershell = false
    var rdp = false
    var rdpPort = 0
    var windowsUser = ""
    var rustdesk = false
    var rustdeskId = ""
    var password = ""
    var windowsPassword = ""
    var rustdeskPassword = ""
    var teamviewer = false
    var teamviewerId = ""
    var teamviewerPassword = ""
    var vnc = false
    var vncPort = 0
    var vncUser = ""
    var vncPassword = ""
    var vncViewOnly = false
    var vncScaling = ""
    // New in version 2: the host's web pages, notes, favourite mark and kind of machine.
    var web: [WebLogin] = []
    var notes = ""
    var favorite = false
    var kind = ""
    // Schema 3: Wake-on-LAN and the host's file share. The phone carries them along.
    var mac = ""
    var smb = false
    var smbShare = ""
    /// Schema 6: a second way to the same machine (its Tailscale name, say), and
    /// when a session to the host last really stood.
    var address2 = ""
    var lastOk: UInt64 = 0
    /// Schema 7: a TeamViewer session link (https on teamviewer.com), opened instead of
    /// the ID or besides it. It can carry a session's token: never shown in the history.
    var teamviewerLink = ""
    /// Schema 10: what puts the machine to sleep again (run over SSH after a session it
    /// was woken for), and the name of the Vaultwarden entry its password is read from.
    var sleepCommand = ""
    var vaultItem = ""
    /// Schema 11: what a Remote Desktop session may use of the device it runs on. nil: a
    /// host from before, everything as it was. And the way the clipboard goes over VNC:
    /// "" = as in the settings, "off", "in", "both".
    var rdpShare: RdpShare?
    var vncClipboard = ""

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(UInt64.self, forKey: .id) ?? 0
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        address = try c.decodeIfPresent(String.self, forKey: .address) ?? ""
        port = try c.decodeIfPresent(Int.self, forKey: .port) ?? 22
        username = try c.decodeIfPresent(String.self, forKey: .username) ?? ""
        identityFile = try c.decodeIfPresent(String.self, forKey: .identityFile) ?? ""
        group = try c.decodeIfPresent(String.self, forKey: .group) ?? ""
        tags = try c.decodeIfPresent(String.self, forKey: .tags) ?? ""
        color = try c.decodeIfPresent(Int.self, forKey: .color) ?? 0
        startupCommand = try c.decodeIfPresent(String.self, forKey: .startupCommand) ?? ""
        lastConnected = try c.decodeIfPresent(UInt64.self, forKey: .lastConnected) ?? 0
        agentForwarding = try c.decodeIfPresent(Bool.self, forKey: .agentForwarding) ?? false
        jumpHost = try c.decodeIfPresent(String.self, forKey: .jumpHost) ?? ""
        ssh = try c.decodeIfPresent(Bool.self, forKey: .ssh) ?? true
        powershell = try c.decodeIfPresent(Bool.self, forKey: .powershell) ?? false
        rdp = try c.decodeIfPresent(Bool.self, forKey: .rdp) ?? false
        rdpPort = try c.decodeIfPresent(Int.self, forKey: .rdpPort) ?? 0
        windowsUser = try c.decodeIfPresent(String.self, forKey: .windowsUser) ?? ""
        rustdesk = try c.decodeIfPresent(Bool.self, forKey: .rustdesk) ?? false
        rustdeskId = try c.decodeIfPresent(String.self, forKey: .rustdeskId) ?? ""
        password = try c.decodeIfPresent(String.self, forKey: .password) ?? ""
        windowsPassword = try c.decodeIfPresent(String.self, forKey: .windowsPassword) ?? ""
        rustdeskPassword = try c.decodeIfPresent(String.self, forKey: .rustdeskPassword) ?? ""
        teamviewer = try c.decodeIfPresent(Bool.self, forKey: .teamviewer) ?? false
        teamviewerId = try c.decodeIfPresent(String.self, forKey: .teamviewerId) ?? ""
        teamviewerPassword = try c.decodeIfPresent(String.self, forKey: .teamviewerPassword) ?? ""
        vnc = try c.decodeIfPresent(Bool.self, forKey: .vnc) ?? false
        vncPort = try c.decodeIfPresent(Int.self, forKey: .vncPort) ?? 0
        vncUser = try c.decodeIfPresent(String.self, forKey: .vncUser) ?? ""
        vncPassword = try c.decodeIfPresent(String.self, forKey: .vncPassword) ?? ""
        vncViewOnly = try c.decodeIfPresent(Bool.self, forKey: .vncViewOnly) ?? false
        vncScaling = try c.decodeIfPresent(String.self, forKey: .vncScaling) ?? ""
        web = try c.decodeIfPresent([WebLogin].self, forKey: .web) ?? []
        notes = try c.decodeIfPresent(String.self, forKey: .notes) ?? ""
        favorite = try c.decodeIfPresent(Bool.self, forKey: .favorite) ?? false
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        mac = try c.decodeIfPresent(String.self, forKey: .mac) ?? ""
        smb = try c.decodeIfPresent(Bool.self, forKey: .smb) ?? false
        smbShare = try c.decodeIfPresent(String.self, forKey: .smbShare) ?? ""
        address2 = try c.decodeIfPresent(String.self, forKey: .address2) ?? ""
        lastOk = try c.decodeIfPresent(UInt64.self, forKey: .lastOk) ?? 0
        teamviewerLink = try c.decodeIfPresent(String.self, forKey: .teamviewerLink) ?? ""
        sleepCommand = try c.decodeIfPresent(String.self, forKey: .sleepCommand) ?? ""
        vaultItem = try c.decodeIfPresent(String.self, forKey: .vaultItem) ?? ""
        rdpShare = try c.decodeIfPresent(RdpShare.self, forKey: .rdpShare)
        vncClipboard = try c.decodeIfPresent(String.self, forKey: .vncClipboard) ?? ""
    }

    /// The fields that came with schema 3.
    var hasV6Fields: Bool {
        !address2.isEmpty || lastOk != 0
    }

    mutating func takeV6Fields(from other: Host) {
        address2 = other.address2
        lastOk = other.lastOk
    }

    /// The field that came with schema 7.
    var hasV7Fields: Bool {
        !teamviewerLink.isEmpty
    }

    mutating func takeV7Fields(from other: Host) {
        teamviewerLink = other.teamviewerLink
    }

    /// The fields that came with schema 10.
    var hasV10Fields: Bool {
        !sleepCommand.isEmpty || !vaultItem.isEmpty
    }

    mutating func takeV10Fields(from other: Host) {
        sleepCommand = other.sleepCommand
        vaultItem = other.vaultItem
    }

    /// The fields that came with schema 11.
    var hasV11Fields: Bool {
        rdpShare != nil || !vncClipboard.isEmpty
    }

    mutating func takeV11Fields(from other: Host) {
        rdpShare = other.rdpShare
        vncClipboard = other.vncClipboard
    }

    /// The name `remoteLinks` gives the stored TeamViewer session link.
    static var sessionLinkName: String { tr("TeamViewer-Sitzungslink", "TeamViewer session link") }

    /// A TeamViewer session link as it may be opened: https on teamviewer.com or one of
    /// its subdomains, without user name, port, blanks or backslashes. Nothing else is
    /// opened: the field travels with the sync. The same rule as `teamviewer_link` in
    /// the Windows/Mac app.
    static func teamviewerSessionLink(_ input: String) -> URL? {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let odd = s.unicodeScalars.contains { $0.properties.isWhitespace || $0.properties.generalCategory == .control || $0 == "\\" }
        guard s.utf8.count <= 2000, !odd, s.prefix(8).lowercased() == "https://" else { return nil }
        let host = s.dropFirst(8).prefix { $0 != "/" && $0 != "?" && $0 != "#" }.lowercased()
        let plain = !host.isEmpty && host.unicodeScalars.allSatisfy { ($0.isASCII && CharacterSet.alphanumerics.contains($0)) || $0 == "." || $0 == "-" }
        guard plain, host == "teamviewer.com" || host.hasSuffix(".teamviewer.com") else { return nil }
        return URL(string: s)
    }

    var hasV3Fields: Bool {
        !mac.isEmpty || smb || !smbShare.isEmpty
    }

    mutating func takeV3Fields(from other: Host) {
        mac = other.mac
        smb = other.smb
        smbShare = other.smbShare
    }

    /// Whether the host carries anything only version 2 knows.
    var hasV2Fields: Bool {
        !web.isEmpty || !notes.isEmpty || favorite || !kind.isEmpty
    }

    mutating func takeV2Fields(from other: Host) {
        web = other.web
        notes = other.notes
        favorite = other.favorite
        kind = other.kind
    }

    var displayName: String {
        label.trimmingCharacters(in: .whitespaces).isEmpty ? address : label
    }

    var tagList: [String] {
        tags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    /// The key's file name, whether the path came from Windows or elsewhere.
    var keyName: String {
        let path = identityFile.trimmingCharacters(in: .whitespaces)
        return path.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? ""
    }

    /// The kinds of connection besides SSH, each with the link its iPhone/iPad app opens:
    /// Microsoft's Windows App (rdp://), RustDesk, TeamViewer and a VNC viewer (vnc://,
    /// e.g. RealVNC Viewer or Screens for the Mac's screen sharing).
    var remoteLinks: [RemoteLink] { remoteLinks(sshConfig: "") }

    /// `sshConfig` is the app's SSH configuration: a host taken from it carries the alias
    /// as its address, and the other apps need the machine the alias points to.
    func remoteLinks(sshConfig: String) -> [RemoteLink] {
        var out: [RemoteLink] = []
        let typed = address.trimmingCharacters(in: .whitespaces)
        let addr = SSHConfig.resolve(typed, in: sshConfig).hostName ?? typed
        func enc(_ s: String) -> String { s.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? s }
        // For the rdp link every character but letters, digits and "-._" is encoded, the
        // colons too: left as they are, iOS reads "s:198.51.100.85:3389" as a host with a
        // port, finds it invalid and makes no link at all.
        func strict(_ s: String) -> String {
            var ok = CharacterSet.alphanumerics
            ok.insert(charactersIn: "-._")
            return s.addingPercentEncoding(withAllowedCharacters: ok) ?? s
        }
        if rdp, !addr.isEmpty {
            let p = rdpPort == 0 ? 3389 : rdpPort
            var s = "rdp://full%20address=s%3A\(strict(addr))%3A\(p)"
            let user = windowsUser.isEmpty ? username : windowsUser
            if !user.isEmpty { s += "&username=s%3A\(strict(user))" }
            if let u = URL(string: s) { out.append(RemoteLink(name: tr("Remotedesktop", "Remote Desktop"), symbol: "display", url: u)) }
        }
        if rustdesk {
            let id = rustdeskId.filter { !$0.isWhitespace }
            var s = "rustdesk://connection/new/\(enc(id.isEmpty ? addr : id))"
            if !rustdeskPassword.isEmpty { s += "?password=\(enc(rustdeskPassword))" }
            if let u = URL(string: s) { out.append(RemoteLink(name: "RustDesk", symbol: "rectangle.on.rectangle", url: u)) }
        }
        if teamviewer {
            let id = teamviewerId.filter { $0.isNumber }
            if !id.isEmpty, let u = URL(string: "teamviewer10://control?device=\(id)") { out.append(RemoteLink(name: "TeamViewer", symbol: "arrow.left.arrow.right.circle", url: u)) }
            if let u = Host.teamviewerSessionLink(teamviewerLink) { out.append(RemoteLink(name: Host.sessionLinkName, symbol: "link", url: u)) }
        }
        if vnc {
            let p = vncPort == 0 ? 5900 : vncPort
            let user = vncUser.isEmpty ? "" : "\(enc(vncUser))@"
            if let u = URL(string: "vnc://\(user)\(enc(addr)):\(p)") { out.append(RemoteLink(name: tr("Bildschirmfreigabe (VNC)", "Screen sharing (VNC)"), symbol: "eye", url: u)) }
        }
        return out
    }

    var subtitle: String {
        var s = username.isEmpty ? address : "\(username)@\(address)"
        if port != 22 && port != 0 { s += ":\(port)" }
        return s
    }
}

/// One web page of a host and how to sign in there (same fields as on the PC).
struct WebLogin: Codable, Hashable {
    /// A number of its own (schema 9): a workspace names its page by it, so the page
    /// stays the same one when it is renamed, moved or given another address – and no
    /// other page of the same name stands in once it is deleted. 0: not numbered yet
    /// (`WebPages.number` does that).
    var id: UInt64 = 0
    var label = ""
    var url = ""
    var username = ""
    var password = ""
    var fill = false
    var submit = false
    var selfSigned = false

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(UInt64.self, forKey: .id) ?? 0
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        url = try c.decodeIfPresent(String.self, forKey: .url) ?? ""
        username = try c.decodeIfPresent(String.self, forKey: .username) ?? ""
        password = try c.decodeIfPresent(String.self, forKey: .password) ?? ""
        fill = try c.decodeIfPresent(Bool.self, forKey: .fill) ?? false
        submit = try c.decodeIfPresent(Bool.self, forKey: .submit) ?? false
        selfSigned = try c.decodeIfPresent(Bool.self, forKey: .selfSigned) ?? false
    }

    /// The address with a scheme: "198.51.100.43:8006" becomes "https://198.51.100.43:8006".
    var fullURL: String {
        let u = url.trimmingCharacters(in: .whitespaces)
        return u.isEmpty || u.contains("://") ? u : "https://\(u)"
    }

    /// Scheme, host and port of the page: the sign-in is only ever filled in there.
    var origin: String {
        let u = fullURL
        guard let r = u.range(of: "://") else { return "" }
        let scheme = u[..<r.lowerBound].lowercased()
        let rest = u[r.upperBound...]
        let host = rest.split(whereSeparator: { $0 == "/" || $0 == "?" || $0 == "#" }).first.map(String.init) ?? ""
        return "\(scheme)://\(host.lowercased())"
    }

    var displayName: String {
        let l = label.trimmingCharacters(in: .whitespaces)
        if !l.isEmpty { return l }
        return origin.components(separatedBy: "://").last ?? origin
    }
}

/// Another way to connect: its name, pictogram and the link its app opens.
struct RemoteLink: Hashable {
    let name: String
    let symbol: String
    let url: URL
}

struct Snippet: Codable, Identifiable, Hashable {
    var id: UInt64 = 0
    var name = ""
    var command = ""
    var group = ""

    init(id: UInt64 = 0, name: String = "", command: String = "", group: String = "") {
        self.id = id
        self.name = name
        self.command = command
        self.group = group
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(UInt64.self, forKey: .id) ?? 0
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        command = try c.decodeIfPresent(String.self, forKey: .command) ?? ""
        group = try c.decodeIfPresent(String.self, forKey: .group) ?? ""
    }
}

enum ForwardKind: String, Codable, Hashable {
    case local = "Local"
    case remote = "Remote"
    case dynamic = "Dynamic"
}

/// Port forwarding rules are kept and passed along with backups; on iOS they
/// are only shown, because iOS stops background connections.
struct Forward: Codable, Identifiable, Hashable {
    var id: UInt64 = 0
    var label = ""
    var hostId: UInt64 = 0
    var kind: ForwardKind = .local
    var bindPort = 0
    var destHost = ""
    var destPort = 0

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(UInt64.self, forKey: .id) ?? 0
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        hostId = try c.decodeIfPresent(UInt64.self, forKey: .hostId) ?? 0
        kind = (try? c.decodeIfPresent(ForwardKind.self, forKey: .kind)) ?? .local
        bindPort = try c.decodeIfPresent(Int.self, forKey: .bindPort) ?? 0
        destHost = try c.decodeIfPresent(String.self, forKey: .destHost) ?? ""
        destPort = try c.decodeIfPresent(Int.self, forKey: .destPort) ?? 0
    }

    var describe: String {
        switch kind {
        case .local: return "localhost:\(bindPort) → \(destHost):\(destPort)"
        case .remote: return tr("entfernt :\(bindPort) → \(destHost):\(destPort)", "remote :\(bindPort) → \(destHost):\(destPort)")
        case .dynamic: return tr("SOCKS-Proxy auf localhost:\(bindPort)", "SOCKS proxy on localhost:\(bindPort)")
        }
    }
}

/// One side of a workspace: a kind of connection to a host, named as the Windows/Mac
/// app names it ("ssh", "web", "vnc", "rdp" …). Shown and edited in WorkspaceScreen.swift.
struct WorkspacePane: Codable, Equatable {
    var hostId: UInt64 = 0
    var kind = ""
    /// For a web page: which of the host's pages, by the page's number (schema 9).
    var webId: UInt64?
    /// The page's address and label as they were when it was last found. Older apps
    /// (before schema 9) know the page only by these; here they say what is missing
    /// when the page is gone, and find a page that was numbered anew (see `webPage`).
    var webUrl: String?
    var webLabel: String?

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        hostId = try c.decodeIfPresent(UInt64.self, forKey: .hostId) ?? 0
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        let number = try c.decodeIfPresent(UInt64.self, forKey: .webId) ?? 0
        webId = number == 0 ? nil : number
        webUrl = try c.decodeIfPresent(String.self, forKey: .webUrl)
        webLabel = try c.decodeIfPresent(String.self, forKey: .webLabel)
    }
}

/// What a workspace's web side points at.
enum WebPageRef: Equatable {
    /// The host's page number `i` in its list.
    case found(Int)
    /// The page was deleted (or the host has none).
    case gone
    /// An older entry without a number, and more than one page fits it.
    case unclear
}

extension WorkspacePane {
    /// Which of the host's web pages this side means. (The same rules as
    /// `Pane::web_page` in the Windows/Mac app.)
    ///
    /// With a number: that page, wherever it stands now and whatever it is called.
    /// Is there no page of that number, only a page with the very same address and
    /// label counts (the same page numbered anew, as after two devices' first sync);
    /// another page that merely has the same name does not.
    ///
    /// Without a number (saved before schema 9): by the address, else by the label –
    /// but only if exactly one page fits. Until 2.2.10 the first one that fitted was
    /// taken, which could quietly be another page.
    func webPage(in h: Host) -> WebPageRef {
        let url = webUrl ?? ""
        let label = webLabel ?? ""
        /// The only page that fits; -1 for none, -2 for several.
        func one(_ fits: (WebLogin) -> Bool) -> Int {
            let hits = h.web.indices.filter { fits(h.web[$0]) }
            return hits.count == 1 ? hits[0] : (hits.isEmpty ? -1 : -2)
        }
        let twin: (WebLogin) -> Bool = { $0.url == url && $0.label == label }
        if let number = webId, number != 0 {
            if let i = h.web.firstIndex(where: { $0.id == number }) { return .found(i) }
            let i = one(twin)
            return i >= 0 ? .found(i) : .gone
        }
        if url.isEmpty && label.isEmpty { return h.web.isEmpty ? .gone : .found(0) }
        if !url.isEmpty {
            let i = one { $0.url == url }
            if i >= 0 { return .found(i) }
            if i == -2 {
                // Several pages at this address: the one that also has the label.
                let j = one(twin)
                return j >= 0 ? .found(j) : .unclear
            }
        }
        if label.isEmpty { return .gone }
        let i = one { $0.label == label }
        return i >= 0 ? .found(i) : (i == -1 ? .gone : .unclear)
    }

    /// The page's place in the host's list, if this side means exactly one.
    func webIndex(in h: Host) -> Int? {
        if case .found(let i) = webPage(in: h) { return i }
        return nil
    }

    /// What to call the page this side was saved with, when it can't be found.
    var webHint: String {
        let label = webLabel ?? ""
        return label.isEmpty ? (webUrl ?? "") : label
    }

    /// Points this side at the host's web page `index` (the one it already means, or
    /// the first, if none is given) – or at none, if this side isn't a web page.
    mutating func point(atWebOf h: Host?, index: Int? = nil) {
        guard kind == "web", let h, !h.web.isEmpty else {
            webId = nil
            webUrl = nil
            webLabel = nil
            return
        }
        let i = index ?? webIndex(in: h) ?? 0
        guard h.web.indices.contains(i) else { return }
        webId = h.web[i].id == 0 ? nil : h.web[i].id
        webUrl = h.web[i].url
        webLabel = h.web[i].label
    }
}

/// The numbers of the hosts' web pages (schema 9).
enum WebPages {
    /// The number a web page gets when it has none: worked out from the host, the
    /// page's address and label, and `n` for the second, third … page that is alike.
    /// Two devices that number the same page each for themselves (both updated, then
    /// synced) arrive at the same number that way, so the sync sees one change, not
    /// two. FNV-1a, cut to 53 bits like every id; `web_page_id` in the Windows/Mac app
    /// computes the same.
    static func id(hostId: UInt64, url: String, label: String, n: Int) -> UInt64 {
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        for b in "\(hostId)\n\(url)\n\(label)\n\(n)".utf8 {
            h ^= UInt64(b)
            h = h &* 0x0000_0100_0000_01b3
        }
        return max(h & ((1 << 53) - 1), 1)
    }

    /// Gives every web page a number that has none, and brings the workspaces' web
    /// sides up to date: a side that means exactly one page carries that page's
    /// number, address and label afterwards. A side whose page is gone or unclear
    /// stays as it is – the workspace says so when opened, and "Arbeitsbereich
    /// bearbeiten" asks for the page. Returns whether anything changed.
    @discardableResult
    static func number(hosts: inout [Host], workspaces: inout [Workspace]) -> Bool {
        var changed = false
        for i in hosts.indices where !hosts[i].web.isEmpty {
            // A number used twice within one host stays with the first page.
            var taken = Set<UInt64>()
            for k in hosts[i].web.indices where hosts[i].web[k].id != 0 {
                if !taken.insert(hosts[i].web[k].id).inserted {
                    hosts[i].web[k].id = 0
                }
            }
            for k in hosts[i].web.indices where hosts[i].web[k].id == 0 {
                var n = 0
                var number = id(hostId: hosts[i].id, url: hosts[i].web[k].url, label: hosts[i].web[k].label, n: n)
                while !taken.insert(number).inserted {
                    n += 1
                    number = id(hostId: hosts[i].id, url: hosts[i].web[k].url, label: hosts[i].web[k].label, n: n)
                }
                hosts[i].web[k].id = number
                changed = true
            }
        }
        for i in workspaces.indices {
            for side in [\Workspace.left, \Workspace.right] {
                let pane = workspaces[i][keyPath: side]
                guard pane.kind == "web", let h = hosts.first(where: { $0.id == pane.hostId }),
                      case .found(let k) = pane.webPage(in: h) else { continue }
                var now = pane
                now.point(atWebOf: h, index: k)
                if now != pane {
                    workspaces[i][keyPath: side] = now
                    changed = true
                }
            }
        }
        return changed
    }
}

extension Vault {
    /// See `WebPages.number`.
    @discardableResult
    mutating func numberWebPages() -> Bool {
        WebPages.number(hosts: &hosts, workspaces: &workspaces)
    }
}

/// Two connections side by side under one name ("Server 1 · Proxmox").
struct Workspace: Codable, Equatable {
    var id: UInt64 = 0
    var name = ""
    var left: WorkspacePane
    var right: WorkspacePane
}

struct HistoryEntry: Codable, Hashable {
    var time: UInt64 = 0
    var hostLabel = ""
    var target = ""
    var kind = ""

    init(time: UInt64, hostLabel: String, target: String, kind: String) {
        self.time = time
        self.hostLabel = hostLabel
        self.target = target
        self.kind = kind
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        time = try c.decodeIfPresent(UInt64.self, forKey: .time) ?? 0
        hostLabel = try c.decodeIfPresent(String.self, forKey: .hostLabel) ?? ""
        target = try c.decodeIfPresent(String.self, forKey: .target) ?? ""
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
    }
}

struct Vault: Codable {
    var nextId: UInt64 = 0
    var hosts: [Host] = []
    var snippets: [Snippet] = []
    var forwards: [Forward] = []
    var history: [HistoryEntry] = []
    /// "Verlauf leeren" as an event (schema 5): everything up to this moment (Unix
    /// seconds) is gone on every device, also when another one still carries it.
    var historyCleared: UInt64 = 0
    /// Schema 6: the workspaces, the same ones as in the Windows/Mac app.
    var workspaces: [Workspace] = []
    var terminalFontSize: Double = 14
    // Windows-only settings, kept so they survive a round trip.
    var uiZoom: Double = 0
    var localShell = ""
    var keepaliveSecs = 0
    var historyOff = false
    /// 2 = written by version 2, which knows the hosts' web pages, notes and favourites.
    var schema = 0
    /// Schema 4: the Windows/Mac app's built-in RustDesk client's server, carried along.
    var rustdeskServer: [String: String] = [:]
    /// The hosts last ticked for a snippet, by its command (as the Windows app keeps them).
    var snippetTargets: [String: [UInt64]] = [:]
    /// Schema 8: marks on SSH keys that every device follows – retired keys and keys
    /// that belong to one device (KeyMarks.swift). Synced.
    var keyMarks: [KeyMark] = []
    /// "Sicherheit und Freigaben" (Safety.swift): this device's own choices, not synced.
    var safety = Safety()

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        nextId = try c.decodeIfPresent(UInt64.self, forKey: .nextId) ?? 0
        hosts = try c.decodeIfPresent([Host].self, forKey: .hosts) ?? []
        snippets = try c.decodeIfPresent([Snippet].self, forKey: .snippets) ?? []
        forwards = try c.decodeIfPresent([Forward].self, forKey: .forwards) ?? []
        history = try c.decodeIfPresent([HistoryEntry].self, forKey: .history) ?? []
        historyCleared = try c.decodeIfPresent(UInt64.self, forKey: .historyCleared) ?? 0
        workspaces = try c.decodeIfPresent([Workspace].self, forKey: .workspaces) ?? []
        terminalFontSize = try c.decodeIfPresent(Double.self, forKey: .terminalFontSize) ?? 14
        uiZoom = try c.decodeIfPresent(Double.self, forKey: .uiZoom) ?? 0
        localShell = try c.decodeIfPresent(String.self, forKey: .localShell) ?? ""
        keepaliveSecs = try c.decodeIfPresent(Int.self, forKey: .keepaliveSecs) ?? 0
        historyOff = try c.decodeIfPresent(Bool.self, forKey: .historyOff) ?? false
        schema = try c.decodeIfPresent(Int.self, forKey: .schema) ?? 0
        rustdeskServer = try c.decodeIfPresent([String: String].self, forKey: .rustdeskServer) ?? [:]
        snippetTargets = try c.decodeIfPresent([String: [UInt64]].self, forKey: .snippetTargets) ?? [:]
        keyMarks = try c.decodeIfPresent([KeyMark].self, forKey: .keyMarks) ?? []
        safety = try c.decodeIfPresent(Safety.self, forKey: .safety) ?? Safety()
    }

    /// The schema number version 2 writes.
    static let currentSchema = 11

    /// Time-based like the Windows app, so new entries on different devices don't collide.
    mutating func newId() -> UInt64 {
        let timeBased = UInt64(Date().timeIntervalSince1970 * 1000) * 1000 + UInt64.random(in: 0..<1000)
        nextId = max(nextId + 1, timeBased)
        return nextId
    }

    func host(_ id: UInt64) -> Host? {
        hosts.first { $0.id == id }
    }

    var groups: [String] {
        Array(Set(hosts.map { $0.group.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }))
            .sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }
    }

    mutating func log(_ label: String, _ target: String, _ kind: String) {
        if historyOff { return }
        // Never at or before the moment the history was last cleared.
        history.insert(HistoryEntry(time: max(now(), historyCleared + 1), hostLabel: label, target: target, kind: kind), at: 0)
        if history.count > 200 { history.removeLast(history.count - 200) }
    }

    /// "Verlauf leeren": empties the history and notes when, so the sync carries the
    /// clearing to the other devices instead of bringing their copies back.
    mutating func clearHistory() {
        history.removeAll()
        historyCleared = max(now(), historyCleared)
    }
}

func now() -> UInt64 {
    UInt64(Date().timeIntervalSince1970)
}

func ago(_ t: UInt64) -> String {
    let d = now() > t ? now() - t : 0
    switch d {
    case 0..<60: return tr("gerade eben", "just now")
    case 60..<3600: return tr("vor \(d / 60) Min.", "\(d / 60) min ago")
    case 3600..<86400: return tr("vor \(d / 3600) Std.", "\(d / 3600) h ago")
    case 86400..<172800: return tr("vor 1 Tag", "1 day ago")
    default: return tr("vor \(d / 86400) Tagen", "\(d / 86400) days ago")
    }
}

extension JSONDecoder {
    static var snake: JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }
}

extension JSONEncoder {
    static var snake: JSONEncoder {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        e.outputFormatting = [.prettyPrinted, .sortedKeys]
        return e
    }
}
