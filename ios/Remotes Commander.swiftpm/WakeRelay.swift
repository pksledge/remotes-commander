import Foundation
import SwiftUI
@preconcurrency import Citadel
import NIOCore

// The SSH part of waking a machine (see WakePlan.swift), for the home network: sign in
// on the "Weckhost" at home, run the little send command there, say what came of it.
enum WakeRelay {
    private static let key = "rc.weckhost"

    /// The host chosen to wake through (per device; nil = not chosen yet).
    static var relayId: UInt64? {
        get { (UserDefaults.standard.object(forKey: key) as? NSNumber)?.uint64Value }
        set {
            if let newValue { UserDefaults.standard.set(NSNumber(value: newValue), forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
        }
    }

    /// Hosts that can be the Weckhost: SSH on, an address.
    @MainActor static func candidates(_ app: AppState, except: UInt64? = nil) -> [Host] {
        app.vault.hosts.filter { $0.ssh && !$0.address.trimmingCharacters(in: .whitespaces).isEmpty && $0.id != except }
    }

    /// Whether what `wake` said means the packet went out, in either language.
    static func wasSent(_ said: String) -> Bool {
        said.hasPrefix("Weckpaket") || said.hasPrefix("Wake packet")
    }

    /// Wakes `target` through `relay`; returns what to tell the person. `quiet`: nobody is
    /// there to be asked whether a new wake host is the right one (a shortcut).
    @MainActor static func wake(_ target: Host, via relay: Host, app: AppState, quiet: Bool = false) async -> String {
        guard let mac = WakePlan.macHex(target.mac) else {
            return tr("Die MAC-Adresse „\(target.mac)“ ist nicht lesbar (erwartet z. B. 00:11:22:33:44:55).", "The MAC address “\(target.mac)” is not readable (expected e.g. 00:11:22:33:44:55).")
        }
        guard let command = WakePlan.command(macHex: mac, broadcasts: WakePlan.broadcasts(address: target.address, tags: target.tags)) else {
            return tr("Das Weckpaket ließ sich nicht zusammenstellen.", "The wake packet could not be put together.")
        }
        let (one, why) = await Tresor.shared.filled(relay, .ssh, app: app)
        guard let relay = one else { return tr("Abgebrochen.", "Cancelled.") }
        if let why { return why }
        let password = relay.password.isEmpty ? nil : relay.password
        // Only the home address – not the second (Tailscale) one: no SSH from outside.
        let addresses = [relay.address.trimmingCharacters(in: .whitespaces)]
        var tried: [String] = []
        for address in addresses where !address.isEmpty {
            var way = relay
            way.address = address
            let t = TerminalSession.target(for: way, app: app)
            if t.key == nil && password == nil {
                return tr("Für den Weckhost „\(relay.displayName)“ ist weder ein SSH-Schlüssel noch ein Kennwort hinterlegt.", "Neither an SSH key nor a password is saved for the wake host “\(relay.displayName)”.")
            }
            // First a knock with a firm limit: a connection a firewall or a Tailscale rule
            // drops silently would otherwise keep the SSH sign-in waiting for over a minute.
            let knock = await Reach.knock(t.host, t.port, timeout: knockSeconds)
            guard knock.answers else {
                tried.append("\(t.host):\(t.port) \(short(knock))")
                continue
            }
            let pattern = KnownHosts.pattern(host: t.host, port: t.port)
            var outcome = Outcome.timedOut
            // Once more after a new wake host was confirmed. The time limit is that of each
            // sign-in; it does not run while the person looks the fingerprint up.
            for _ in 0..<2 {
                let check = HostKeyCheck(pattern: pattern, known: app.knownHosts, ask: !quiet || app.vault.safety.acceptsNewServers)
                outcome = await run(command, host: t.host, port: t.port, user: t.user, key: t.key, password: password, check: check)
                guard var q = check.question else { break }
                if quiet && q.otherKind { break }
                q.name = relay.displayName
                do { _ = try await NewServer.settle(q) } catch {
                    outcome = .failed(error.localizedDescription)
                    break
                }
            }
            switch outcome {
            case .output(let out):
                if out.contains(WakePlan.done) {
                    return tr("Weckpaket für \(target.displayName) (\(WakePlan.pretty(mac))) über \(relay.displayName) gesendet. Ein Rechner braucht meist 10 bis 30 Sekunden, bis er antwortet.", "Wake packet for \(target.displayName) (\(WakePlan.pretty(mac))) sent via \(relay.displayName). A computer usually takes 10 to 30 seconds to respond.")
                }
                let said = out.trimmingCharacters(in: .whitespacesAndNewlines)
                return said.isEmpty || said.contains("python3")
                    ? tr("Auf \(relay.displayName) fehlt python3 – damit sendet der Weckhost das Paket. Einen anderen Weckhost wählen (Einstellungen › Aufwecken).", "\(relay.displayName) has no python3 – the wake host needs it to send the packet. Choose another wake host (Settings › Wake).")
                    : tr("\(relay.displayName) hat das Weckpaket nicht gesendet: \(String(said.prefix(200)))", "\(relay.displayName) did not send the wake packet: \(String(said.prefix(200)))")
            case .failed(let why):
                tried.append("\(t.host):\(t.port) \(why)")
            case .timedOut:
                tried.append(tr("\(t.host):\(t.port) Anmeldung ohne Antwort (\(Int(signInSeconds)) s)", "\(t.host):\(t.port) no response to the login (\(Int(signInSeconds)) s)"))
            }
        }
        return tr("Weckhost „\(relay.displayName)“ nicht erreichbar – \(tried.joined(separator: "; ")). Der Weckhost ist per SSH nur im Heimnetz erreichbar.", "Wake host “\(relay.displayName)” not reachable – \(tried.joined(separator: "; ")). The wake host is only reachable via SSH on the home network.")
    }

    /// Wakes without any question on the screen (a shortcut, Siri), the same ways as
    /// `WakeFlow`; whether the call went out, and what to say.
    @MainActor static func wakeQuietly(_ h: Host, app: AppState) async -> (sent: Bool, said: String) {
        guard WakePlan.macHex(h.mac) != nil else {
            return (false, tr("Für \(h.displayName) ist keine MAC-Adresse eingetragen.", "No MAC address is entered for \(h.displayName)."))
        }
        let before = ""
        guard let id = relayId, let relay = app.vault.host(id), relay.id != h.id else {
            return (false, before + tr("Es ist kein Weckhost gewählt (Einstellungen › Aufwecken).", "No wake host is chosen (Settings › Wake)."))
        }
        let said = await wake(h, via: relay, app: app, quiet: true)
        return (wasSent(said), before + said)
    }

    /// Whether the machine woke: knocks on its ports (SSH, Remotedesktop, VNC) at both
    /// its addresses every 5 s for up to `seconds`. Sending only says the packet
    /// went out – this says whether the machine came up. A text to add, or nil when
    /// there is nothing to knock on.
    static func watch(_ h: Host, way: Way? = nil, seconds: Int = 120) async -> (up: Bool, text: String)? {
        let ports = ports(h, way)
        let addresses = [h.address, h.address2].map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard !ports.isEmpty, !addresses.isEmpty else { return nil }
        let start = Date()
        while Date().timeIntervalSince(start) < Double(seconds) {
            try? await Task.sleep(for: .seconds(5))
            if Task.isCancelled { return nil }
            for a in addresses {
                for p in ports where await Reach.knock(a, p, timeout: 2).answers {
                    return (true, tr("\(h.displayName) antwortet nach \(Int(Date().timeIntervalSince(start))) s (\(a):\(p)).", "\(h.displayName) responded after \(Int(Date().timeIntervalSince(start))) s (\(a):\(p))."))
                }
            }
        }
        return (false, tr("\(h.displayName) antwortet nach \(seconds / 60) Minuten noch nicht. Der Weckruf ist rausgegangen – ob der Rechner aufwacht, hängt an seinem Wake-on-LAN (BIOS, Netzwerkkarte, Energiesparplan).", "\(h.displayName) has not responded after \(seconds / 60) minutes. The wake request went out – whether the computer wakes up depends on its Wake-on-LAN setup (BIOS, network card, power plan)."))
    }

    /// Where to knock: the port of the connection that is to be opened, otherwise the
    /// host's own ports. RustDesk and TeamViewer go through their relays and have none.
    static func ports(_ h: Host, _ way: Way?) -> [Int] {
        let ssh = h.port > 0 ? h.port : 22, rdp = h.rdpPort > 0 ? h.rdpPort : 3389, vnc = h.vncPort > 0 ? h.vncPort : 5900
        switch way {
        case .ssh: return [ssh]
        case .rdp: return [rdp]
        case .vnc: return [vnc]
        default:
            var all: [Int] = []
            if h.ssh { all.append(ssh) }
            if h.rdp { all.append(rdp) }
            if h.vnc { all.append(vnc) }
            if all.isEmpty && way != nil { all = [445, 3389, 22, 5900] }
            return all
        }
    }

    /// Does it answer already? Then nothing needs waking.
    static func isUp(_ h: Host, way: Way) async -> Bool {
        for a in [h.address, h.address2].map({ $0.trimmingCharacters(in: .whitespaces) }) where !a.isEmpty {
            for p in ports(h, way) where await Reach.knock(a, p, timeout: 1.5).answers { return true }
        }
        return false
    }


    /// How long a knock on the SSH port may take, and the sign-in with the command.
    static let knockSeconds = 8.0
    static let signInSeconds = 15.0

    private static func short(_ k: Reach.Knock) -> String {
        switch k {
        case .timeout: return tr("keine Antwort (\(Int(knockSeconds)) s)", "no response (\(Int(knockSeconds)) s)")
        case .refused: return tr("abgelehnt – dort lauscht kein SSH", "refused – no SSH is listening there")
        case .unresolved: return tr("Name nicht auflösbar", "name cannot be resolved")
        case .failed(let why): return why
        case .open: return tr("antwortet", "responds")
        }
    }

    enum Outcome: Sendable {
        case output(String)
        case failed(String)
        case timedOut
    }

    /// Signs in, runs the command, returns its output – or gives up after
    /// `signInSeconds` without waiting for the sign-in, which does not hear "cancel".
    /// The host key is checked as the terminal does: known → go on, new → ask, changed → refuse.
    private nonisolated static func run(_ command: String, host: String, port: Int, user: String, key: StoredKey?, password: String?,
                                        check: HostKeyCheck) async -> Outcome {
        await withCheckedContinuation { (done: CheckedContinuation<Outcome, Never>) in
            let once = OnceFlag()
            let finish: @Sendable (Outcome) -> Void = { o in if once.first() { done.resume(returning: o) } }
            Task {
                do {
                    let auth = try TerminalSession.authMethod(user: user, key: key, password: password)
                    let client = try await SSHClient.connect(host: host, port: port, authenticationMethod: auth, hostKeyValidator: .custom(check), reconnect: .never)
                    // A missing python3 says so on stderr, which Citadel reports as an error.
                    let out: String
                    do {
                        out = String(buffer: try await client.executeCommand(command, mergeStreams: true))
                    } catch {
                        out = "\(error)"
                    }
                    try? await client.close()
                    finish(.output(out))
                } catch {
                    finish(.failed(error.localizedDescription))
                }
            }
            Task {
                try? await Task.sleep(for: .seconds(signInSeconds))
                finish(.timedOut)
            }
        }
    }
}

/// Lets only the first of several answers through.
final class OnceFlag: @unchecked Sendable {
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

/// What to wake; with `way` also what to open once the machine answers.
struct WakeWish: Equatable {
    var host: Host
    var way: Way?
    var index = 0
}

/// "Aufwecken" for a host: asks once which host at home sends the packet, then wakes
/// through it and says what came of it. Used by the list and the host's page.
/// A wish with a `way` is "Wecken und verbinden": once the machine answers, `then` is
/// called (`true`: it had really been asleep) instead of a message.
struct WakeFlow: ViewModifier {
    @EnvironmentObject var app: AppState
    @Binding var target: WakeWish?
    var then: ((WakeWish, Bool) -> Void)?
    @State private var wish: WakeWish?
    @State private var choosing: Host?
    @State private var running = false
    /// What the capsule says while it runs; while waiting for the machine it can be closed.
    @State private var status = tr("Weckpaket wird gesendet …", "Sending wake packet …")
    @State private var waiting: Task<(up: Bool, text: String)?, Never>?
    @State private var result: String?

    func body(content: Content) -> some View {
        content
            .onChange(of: target) { _, new in
                guard let new else { return }
                target = nil
                wish = new
                guard let way = new.way, then != nil else {
                    begin(new.host)
                    return
                }
                status = tr("\(new.host.displayName) wird gesucht …", "Looking for \(new.host.displayName) …")
                running = true
                Task {
                    let up = await WakeRelay.isUp(new.host, way: way)
                    running = false
                    if up { then?(new, false) } else { begin(new.host) }
                }
            }
            .confirmationDialog(tr("Aufwecken über …", "Wake via …"), isPresented: Binding(get: { choosing != nil }, set: { if !$0 { choosing = nil } }), presenting: choosing) { h in
                ForEach(WakeRelay.candidates(app, except: h.id)) { relay in
                    Button(relay.displayName) {
                        WakeRelay.relayId = relay.id
                        start(h, via: relay)
                    }
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
            } message: { _ in
                Text(tr("Das Weckpaket kommt vom iPhone nicht ins Heimnetz – ein Rechner dort, der immer läuft, sendet es per SSH. Die Wahl gilt für dieses Gerät; ändern unter Einstellungen › Aufwecken.", "The wake packet cannot get from the iPhone into the home network – a computer there that is always on sends it via SSH. The choice applies to this device; change it under Settings › Wake."))
            }
            .overlay(alignment: .bottom) {
                if running {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text(status).font(.footnote)
                        if let waiting {
                            Button {
                                waiting.cancel()
                            } label: {
                                Image(systemName: "xmark.circle.fill").foregroundStyle(Haus.leise)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(tr("Nicht weiter warten", "Stop waiting"))
                        }
                    }
                    .padding(.horizontal, 14).padding(.vertical, 9)
                    .background(.thinMaterial, in: Capsule())
                    .padding(.bottom, 24)
                }
            }
            .alert(tr("Aufwecken", "Wake"), isPresented: Binding(get: { result != nil }, set: { if !$0 { result = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(result ?? "")
            }
    }

    private func begin(_ h: Host) {
        if let id = WakeRelay.relayId, let relay = app.vault.host(id), relay.id != h.id {
            start(h, via: relay)
        } else {
            choosing = h
        }
    }

    private func start(_ h: Host, via relay: Host) {
        status = tr("Weckpaket wird gesendet …", "Sending wake packet …")
        running = true
        Task {
            let said = await WakeRelay.wake(h, via: relay, app: app)
            if WakeRelay.wasSent(said) {
                await settle(h, said)
                return
            }
            let text = said
            running = false
            result = text
        }
    }


    /// The packet went out: wait (up to 2 min, closable) whether the machine answers,
    /// then say both in one message.
    @MainActor private func settle(_ h: Host, _ sent: String) async {
        status = tr("Gesendet – warte auf \(h.displayName) …", "Sent – waiting for \(h.displayName) …")
        let way = then == nil ? nil : wish?.way
        let watch = Task { await WakeRelay.watch(h, way: way) }
        waiting = watch
        let seen = await watch.value
        waiting = nil
        running = false
        if let wish, wish.way != nil, let then, seen?.up == true, !watch.isCancelled {
            then(wish, true)
        } else if let seen, !watch.isCancelled {
            result = sent.replacingOccurrences(of: tr(" Ein Rechner braucht meist 10 bis 30 Sekunden, bis er antwortet.", " A computer usually takes 10 to 30 seconds to respond."), with: "") + "\n\n" + seen.text
        } else {
            result = sent
        }
    }
}

extension View {
    func wakeFlow(_ target: Binding<WakeWish?>, then: ((WakeWish, Bool) -> Void)? = nil) -> some View { modifier(WakeFlow(target: target, then: then)) }
}
