import Network
import SwiftUI

// Which way to a host: its address, or the second one (its Tailscale name, say) when
// the first doesn't answer – and "Verbindung prüfen", which shows line by line what
// answers and what doesn't. The same idea as reach.rs and check.rs in the Windows/Mac
// app; what this app can't look at from here (signing in over SSH) it says so.

enum Reach {
    /// What a knock on a port brought.
    enum Knock: Equatable, Sendable {
        case open(ms: Int)
        case refused
        case timeout
        case unresolved
        case failed(String)

        var answers: Bool {
            if case .open = self { return true }
            return false
        }

        /// In plain words, as in the Windows/Mac app.
        var text: String {
            switch self {
            case .open(let ms): return tr("antwortet (\(ms) ms)", "responds (\(ms) ms)")
            case .refused: return tr("abgelehnt – der Rechner antwortet, aber auf dem Port lauscht kein Dienst", "refused – the computer responds, but no service is listening on the port")
            case .timeout: return tr("keine Antwort (Zeitüberschreitung) – Rechner aus, Firewall dazwischen oder falscher Weg", "no response (timed out) – computer off, firewall in between or wrong route")
            case .unresolved: return tr("lässt sich nicht auflösen (DNS) – Tippfehler, oder der Name gilt nur in einem anderen Netz", "cannot be resolved (DNS) – typo, or the name is only valid on another network")
            case .failed(let why): return tr("nicht erreichbar (\(why))", "not reachable (\(why))")
            }
        }
    }

    /// The kinds of connection this app makes itself and can choose a way for.
    enum Kind: Sendable { case ssh, vnc, smb, rdp }

    /// Opens a TCP connection to the port and closes it again.
    static func knock(_ host: String, _ port: Int, timeout: Double = 2.0) async -> Knock {
        guard !host.isEmpty, let p = NWEndpoint.Port(rawValue: UInt16(clamping: port)), port > 0 else { return .failed(tr("keine Adresse", "no address")) }
        let connection = NWConnection(host: NWEndpoint.Host(host), port: p, using: .tcp)
        let started = Date()
        let once = Once()
        return await withCheckedContinuation { (done: CheckedContinuation<Knock, Never>) in
            let finish: @Sendable (Knock) -> Void = { result in
                guard once.first() else { return }
                connection.cancel()
                done.resume(returning: result)
            }
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    finish(.open(ms: max(1, Int(Date().timeIntervalSince(started) * 1000))))
                case .waiting(let error), .failed(let error):
                    finish(reading(error))
                default:
                    break
                }
            }
            connection.start(queue: .global(qos: .userInitiated))
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) { finish(.timeout) }
        }
    }

    private static func reading(_ error: NWError) -> Knock {
        switch error {
        case .dns:
            return .unresolved
        case .posix(let code):
            switch code {
            case .ECONNREFUSED: return .refused
            case .ETIMEDOUT: return .timeout
            case .EHOSTUNREACH, .ENETUNREACH, .EHOSTDOWN, .ENETDOWN: return .failed(tr("kein Weg dorthin", "no route there"))
            default: return .failed(error.localizedDescription)
            }
        default:
            return .failed(error.localizedDescription)
        }
    }

    /// The machine and port a kind of connection reaches under this address (an SSH
    /// alias stands for what the app's SSH configuration says).
    static func place(_ address: String, of host: Host, kind: Kind, sshConfig: String) -> (name: String, port: Int) {
        let typed = address.trimmingCharacters(in: .whitespaces)
        let cfg = SSHConfig.resolve(typed, in: sshConfig)
        let name = cfg.hostName ?? typed
        switch kind {
        case .ssh: return (name, (host.port != 22 && host.port != 0) ? host.port : (cfg.port ?? 22))
        case .vnc: return (name, host.vncPort == 0 ? 5900 : host.vncPort)
        case .smb: return (name, 445)
        case .rdp: return (name, host.rdpPort == 0 ? 3389 : host.rdpPort)
        }
    }

    /// The decision alone: the second address is taken only when the first doesn't
    /// answer and the second does. A first address that answers stays the way, whatever
    /// it says afterwards – a changed host key is not something to walk around.
    static func takesSecond(first: Knock, second: Knock?) -> Bool {
        !first.answers && (second?.answers ?? false)
    }

    /// The host as it is to be reached: with its second address in place of the first
    /// when that is the way.
    static func route(_ host: Host, kind: Kind, sshConfig: String) async -> (host: Host, second: Bool) {
        let other = host.address2.trimmingCharacters(in: .whitespaces)
        guard !other.isEmpty, !host.address.trimmingCharacters(in: .whitespaces).isEmpty else { return (host, false) }
        let a = place(host.address, of: host, kind: kind, sshConfig: sshConfig)
        let first = await knock(a.name, a.port)
        if first.answers { return (host, false) }
        let b = place(other, of: host, kind: kind, sshConfig: sshConfig)
        guard takesSecond(first: first, second: await knock(b.name, b.port)) else { return (host, false) }
        var routed = host
        routed.address = other
        return (routed, true)
    }

    /// Lets one of several callbacks through. NWConnection reports on its own queue and
    /// the time limit on another; the lock makes "first" mean one of them.
    private final class Once: @unchecked Sendable {
        private let lock = NSLock()
        private var used = false

        func first() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            if used { return false }
            used = true
            return true
        }
    }
}

// MARK: Verbindung prüfen

// (CheckLine and what a whole report comes to: CheckVerdict.swift)

enum ConnectionCheck {
    /// The ports of the connections set up for this host, in the order of the detail page.
    static func probes(_ h: Host) -> [(name: String, kind: Reach.Kind?, port: Int)] {
        var out: [(String, Reach.Kind?, Int)] = []
        if h.ssh { out.append(("SSH", .ssh, 0)) }
        if h.rdp { out.append((tr("Remotedesktop", "Remote Desktop"), nil, h.rdpPort == 0 ? 3389 : h.rdpPort)) }
        if h.vnc { out.append(("VNC", .vnc, 0)) }
        if h.smb { out.append((tr("Dateifreigabe (SMB)", "File share (SMB)"), .smb, 0)) }
        return out
    }

    /// The ways to the host: its address, and the second one if there is one.
    static func ways(_ h: Host) -> [(label: String, address: String)] {
        let a = h.address.trimmingCharacters(in: .whitespaces)
        let b = h.address2.trimmingCharacters(in: .whitespaces)
        var out: [(String, String)] = []
        if !a.isEmpty { out.append((b.isEmpty ? tr("Adresse", "Address") : tr("Erste Adresse", "First address"), a)) }
        if !b.isEmpty { out.append((tr("Zweite Adresse", "Second address"), b)) }
        return out
    }

    /// Host and port of a web page's address.
    static func webPlace(_ origin: String) -> (host: String, port: Int)? {
        guard let u = URL(string: origin), let h = u.host, !h.isEmpty else { return nil }
        return (h, u.port ?? (u.scheme?.lowercased() == "http" ? 80 : 443))
    }

    /// The SSH port answered: the maintenance look is worth a try.
    static func sshAnswered(_ lines: [CheckLine]) -> Bool {
        lines.contains { $0.mark == .ok && $0.what.hasSuffix(" · SSH") }
    }

    /// Signs in over SSH and looks after the machine: what it said, and the line about the
    /// sign-in. A server not known yet stays that: nothing is accepted in passing.
    @MainActor static func upkeep(_ h: Host, app: AppState) async -> (Upkeep?, CheckLine) {
        let what = tr("SSH-Anmeldung", "SSH login")
        let (u, why) = await Upkeep.look(h, app: app)
        if u != nil { return (u, CheckLine(mark: .ok, what: what, detail: tr("klappt", "works"))) }
        let changed = why == SessionError.hostKeyChanged.text
        return (nil, CheckLine(mark: changed ? .fail : .info, what: changed ? what : tr("Wartungsblick", "Maintenance"), detail: why))
    }

    /// Runs the check and hands over each line as it is found.
    static func run(_ h: Host, sshConfig: String, knownHosts: String, line: @MainActor @Sendable (CheckLine) -> Void) async {
        let probes = probes(h)
        var taken: (label: String, address: String)?
        var firstAnswered = false
        for (index, way) in ways(h).enumerated() {
            let cfg = SSHConfig.resolve(way.address, in: sshConfig)
            if let real = cfg.hostName, real != way.address {
                await line(CheckLine(mark: .info, what: tr("\(way.label) · SSH-Alias", "\(way.label) · SSH alias"), detail: tr("\(way.address) steht in der SSH-Konfiguration der App für \(real), Port \(cfg.port ?? 22)", "\(way.address) stands for \(real), port \(cfg.port ?? 22), in the app's SSH configuration")))
            }
            if probes.isEmpty {
                await line(CheckLine(mark: .info, what: way.label, detail: tr("\(way.address) – für diesen Host ist keine Verbindung mit eigenem Port eingerichtet", "\(way.address) – no connection with its own port is set up for this host")))
                continue
            }
            var answered = false
            for (n, probe) in probes.enumerated() {
                let place: (name: String, port: Int)
                if let kind = probe.kind {
                    place = Reach.place(way.address, of: h, kind: kind, sshConfig: sshConfig)
                } else {
                    place = (cfg.hostName ?? way.address, probe.port)
                }
                let result = await Reach.knock(place.name, place.port)
                await line(CheckLine(mark: result.answers ? .ok : .fail, what: "\(way.label) · \(probe.name)", detail: "\(place.name):\(place.port) \(result.text)"))
                if n == 0 { answered = result.answers }
                if probe.kind == .ssh, result.answers {
                    let known = knownHosts.contains(KnownHosts.pattern(host: place.name, port: place.port))
                    await line(CheckLine(mark: known ? .ok : .info, what: tr("\(way.label) · SSH-Hostschlüssel", "\(way.label) · SSH host key"),
                                         detail: known ? tr("Für \(place.name) ist ein Hostschlüssel bekannt; er wird beim Verbinden verglichen", "A host key is known for \(place.name); it is compared when connecting") : tr("Noch keiner bekannt – der erste wird beim Verbinden gemerkt", "None known yet – the first one is remembered when connecting")))
                }
                // Nothing behind a name that doesn't resolve: the other ports say the same.
                if result == .unresolved { break }
            }
            if index == 0 { firstAnswered = answered }
            if taken == nil, answered, index == 0 || !firstAnswered { taken = way }
        }
        for page in h.web {
            guard let place = webPlace(page.origin) else { continue }
            let result = await Reach.knock(place.host, place.port)
            await line(CheckLine(mark: result.answers ? .ok : .fail, what: "Web · \(page.displayName)", detail: "\(place.host):\(place.port) \(result.text)"))
        }
        if h.teamviewer {
            let id = !h.teamviewerId.filter(\.isNumber).isEmpty
            let link = Host.teamviewerSessionLink(h.teamviewerLink) != nil
            let text = id ? tr("Öffnet die TeamViewer-App mit der ID\(link ? "; der Sitzungslink steht als eigene Zeile bereit" : "")", "Opens the TeamViewer app with the ID\(link ? "; the session link is available as its own row" : "")")
                : (link ? tr("Öffnet den Sitzungslink – in TeamViewer, wenn die App installiert ist, sonst im Browser", "Opens the session link – in TeamViewer if the app is installed, otherwise in the browser") : tr("Weder ID noch gültiger Sitzungslink hinterlegt – eine Verbindung käme nicht zustande", "Neither an ID nor a valid session link is saved – a connection would not be established"))
            await line(CheckLine(mark: id || link ? .info : .fail, what: "TeamViewer", detail: text))
        }
        if !probes.isEmpty, !ways(h).isEmpty {
            if let t = taken {
                await line(CheckLine(mark: .info, what: tr("Weg der App", "Route taken by the app"), detail: "\(t.label): \(t.address)"))
            } else {
                await line(CheckLine(mark: .fail, what: tr("Weg der App", "Route taken by the app"), detail: tr("Keine Adresse antwortet – eine Verbindung käme nicht zustande", "No address responds – a connection would not be established")))
            }
        }
    }
}

/// "Verbindung prüfen" for one host.
struct CheckSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    let host: Host
    @State private var lines: [CheckLine] = []
    @State private var upkeep: Upkeep?
    @State private var running = false
    @State private var round = 0

    var body: some View {
        NavigationStack {
            HausListe {
                if !lines.isEmpty || running {
                    HausKopf {
                        let v = CheckVerdict.of(lines).with(upkeep)
                        HausLage(zustand: running ? .grau : v.mark.zustand,
                                 satz: running ? tr("Prüft …", "Checking …")
                                     : v.mark == .fail ? tr("Etwas antwortet nicht", "Something does not answer")
                                     : v.mark == .warn ? tr("Erreichbar, mit einem Hinweis", "Reachable, with a note")
                                     : v.mark == .ok ? tr("Alles erreichbar", "Everything is reachable") : tr("Nichts mit eigenem Port zu prüfen", "Nothing with its own port to check"),
                                 punkte: running || v.mark == .info ? [] : (v.mark == .ok || CheckVerdict.of(lines).mark == .ok ? [] : [v.text]) + [upkeep?.short ?? ""].filter { !$0.isEmpty })
                    }
                }
                Section {
                    ForEach(lines + (upkeep?.lines ?? [])) { l in
                        CheckLineRow(line: l)
                    }
                    if running {
                        HStack(spacing: 10) {
                            ProgressView().controlSize(.small)
                            Text(tr("prüft …", "checking …")).font(.footnote).foregroundStyle(Haus.leise)
                        }
                    } else if lines.isEmpty {
                        Text(tr("Für diesen Host ist nichts eingerichtet, das sich prüfen ließe.", "Nothing that could be checked is set up for this host.")).foregroundStyle(Haus.leise)
                    }
                } footer: {
                    HausFuss(tr("Geprüft wird von diesem Gerät aus, mit dem Netz, in dem es gerade ist. Über SSH wird nur nachgesehen: Speicher, Updates und Neustart. Verändert wird nichts.", "The check runs from this device, on the network it is currently on. Over SSH it only looks: storage, updates and restart. Nothing is changed."))
                }
            }
            .navigationTitle(tr("\(host.displayName) · Prüfung", "\(host.displayName) · Check"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Schließen", "Close")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Noch einmal", "Again")) { round += 1 }.disabled(running)
                }
            }
            .task(id: round) {
                lines = []
                upkeep = nil
                running = true
                await ConnectionCheck.run(host, sshConfig: app.sshConfig, knownHosts: app.knownHosts) { lines.append($0) }
                if host.ssh, ConnectionCheck.sshAnswered(lines) {
                    let (u, line) = await ConnectionCheck.upkeep(host, app: app)
                    guard !Task.isCancelled else { return }
                    lines.append(line)
                    upkeep = u
                }
                running = false
            }
        }
    }
}

/// What the host list shows on top of itself for these two: the note that the second
/// address was taken, and the check.
struct ReachPresenter: ViewModifier {
    @EnvironmentObject var app: AppState
    @Binding var note: String?
    @Binding var checking: Host?
    /// A RustDesk connection shown inside the app.
    @Binding var rustdesk: RustDeskTarget?
    /// A Remote Desktop connection shown inside the app.
    @Binding var rdp: RdpTarget?

    func body(content: Content) -> some View {
        content
            .sheet(item: $checking) { h in
                CheckSheet(host: h).environmentObject(app)
            }
            .fullScreenCover(item: $rustdesk) { t in
                RustDeskScreen(target: t)
            }
            .fullScreenCover(item: $rdp) { t in
                RdpScreen(target: t)
            }
            .overlay(alignment: .bottom) {
                if let n = note {
                    Text(n)
                        .font(.footnote)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 9)
                        .background(Haus.gelbFlaeche, in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Haus.gelbLinie))
                        .padding(.bottom, 24)
                        .padding(.horizontal, 20)
                        .task(id: n) {
                            try? await Task.sleep(for: .seconds(6))
                            if note == n { note = nil }
                        }
                }
            }
    }
}
