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

    /// Wakes `target` through `relay`; returns what to tell the person.
    @MainActor static func wake(_ target: Host, via relay: Host, app: AppState) async -> String {
        guard let mac = WakePlan.macHex(target.mac) else {
            return "Die MAC-Adresse „\(target.mac)“ ist nicht lesbar (erwartet z. B. 00:11:22:33:44:55)."
        }
        guard let command = WakePlan.command(macHex: mac, broadcasts: WakePlan.broadcasts(address: target.address, tags: target.tags)) else {
            return "Das Weckpaket ließ sich nicht zusammenstellen."
        }
        let password = relay.password.isEmpty ? nil : relay.password
        // Only the home address – not the second (Tailscale) one: no SSH from outside.
        let addresses = [relay.address.trimmingCharacters(in: .whitespaces)]
        var tried: [String] = []
        for address in addresses where !address.isEmpty {
            var way = relay
            way.address = address
            let t = TerminalSession.target(for: way, app: app)
            if t.key == nil && password == nil {
                return "Für den Weckhost „\(relay.displayName)“ ist weder ein SSH-Schlüssel noch ein Kennwort hinterlegt."
            }
            // First a knock with a firm limit: a connection a firewall or a Tailscale rule
            // drops silently would otherwise keep the SSH sign-in waiting for over a minute.
            let knock = await Reach.knock(t.host, t.port, timeout: knockSeconds)
            guard knock.answers else {
                tried.append("\(t.host):\(t.port) \(short(knock))")
                continue
            }
            let pattern = KnownHosts.pattern(host: t.host, port: t.port)
            let known = app.knownHosts
            let learn: @Sendable (String) -> Void = { line in
                Task { @MainActor in app.learnHostKey(line) }
            }
            switch await run(command, host: t.host, port: t.port, user: t.user, key: t.key, password: password, pattern: pattern, known: known, learn: learn) {
            case .output(let out):
                if out.contains(WakePlan.done) {
                    return "Weckpaket für \(target.displayName) (\(WakePlan.pretty(mac))) über \(relay.displayName) gesendet. Ein Rechner braucht meist 10 bis 30 Sekunden, bis er antwortet."
                }
                let said = out.trimmingCharacters(in: .whitespacesAndNewlines)
                return said.isEmpty || said.contains("python3")
                    ? "Auf \(relay.displayName) fehlt python3 – damit sendet der Weckhost das Paket. Einen anderen Weckhost wählen (Einstellungen › Aufwecken)."
                    : "\(relay.displayName) hat das Weckpaket nicht gesendet: \(String(said.prefix(200)))"
            case .failed(let why):
                tried.append("\(t.host):\(t.port) \(why)")
            case .timedOut:
                tried.append("\(t.host):\(t.port) Anmeldung ohne Antwort (\(Int(signInSeconds)) s)")
            }
        }
        return "Weckhost „\(relay.displayName)“ nicht erreichbar – \(tried.joined(separator: "; ")). Der Weckhost ist per SSH nur im Heimnetz erreichbar."
    }

    /// Whether the machine woke: knocks on its ports (SSH, Remotedesktop, VNC) at both
    /// its addresses every 5 s for up to `seconds`. Sending only says the packet
    /// went out – this says whether the machine came up. A text to add, or nil when
    /// there is nothing to knock on.
    static func watch(_ h: Host, seconds: Int = 120) async -> String? {
        var ports: [Int] = []
        if h.ssh { ports.append(h.port > 0 ? h.port : 22) }
        if h.rdp { ports.append(h.rdpPort > 0 ? h.rdpPort : 3389) }
        if h.vnc { ports.append(h.vncPort > 0 ? h.vncPort : 5900) }
        let addresses = [h.address, h.address2].map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard !ports.isEmpty, !addresses.isEmpty else { return nil }
        let start = Date()
        while Date().timeIntervalSince(start) < Double(seconds) {
            try? await Task.sleep(for: .seconds(5))
            if Task.isCancelled { return nil }
            for a in addresses {
                for p in ports where await Reach.knock(a, p, timeout: 2).answers {
                    return "\(h.displayName) antwortet nach \(Int(Date().timeIntervalSince(start))) s (\(a):\(p))."
                }
            }
        }
        return "\(h.displayName) antwortet nach \(seconds / 60) Minuten noch nicht. Der Weckruf ist rausgegangen – ob der Rechner aufwacht, hängt an seinem Wake-on-LAN (BIOS, Netzwerkkarte, Energiesparplan)."
    }


    /// How long a knock on the SSH port may take, and the sign-in with the command.
    static let knockSeconds = 8.0
    static let signInSeconds = 15.0

    private static func short(_ k: Reach.Knock) -> String {
        switch k {
        case .timeout: return "keine Antwort (\(Int(knockSeconds)) s)"
        case .refused: return "abgelehnt – dort lauscht kein SSH"
        case .unresolved: return "Name nicht auflösbar"
        case .failed(let why): return why
        case .open: return "antwortet"
        }
    }

    enum Outcome: Sendable {
        case output(String)
        case failed(String)
        case timedOut
    }

    /// Signs in, runs the command, returns its output – or gives up after
    /// `signInSeconds` without waiting for the sign-in, which does not hear "cancel".
    /// The host key is checked as the terminal does: known → go on, new → remember,
    /// changed → refuse.
    private nonisolated static func run(_ command: String, host: String, port: Int, user: String, key: StoredKey?, password: String?,
                                        pattern: String, known: String, learn: @escaping @Sendable (String) -> Void) async -> Outcome {
        await withCheckedContinuation { (done: CheckedContinuation<Outcome, Never>) in
            let once = OnceFlag()
            let finish: @Sendable (Outcome) -> Void = { o in if once.first() { done.resume(returning: o) } }
            Task {
                do {
                    let check = HostKeyCheck(pattern: pattern, known: known, onNew: learn)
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

/// "Aufwecken" for a host: asks once which host at home sends the packet, then wakes
/// through it and says what came of it. Used by the list and the host's page.
struct WakeFlow: ViewModifier {
    @EnvironmentObject var app: AppState
    @Binding var target: Host?
    @State private var choosing: Host?
    @State private var running = false
    /// What the capsule says while it runs; while waiting for the machine it can be closed.
    @State private var status = "Weckpaket wird gesendet …"
    @State private var waiting: Task<String?, Never>?
    @State private var result: String?

    func body(content: Content) -> some View {
        content
            .onChange(of: target) { _, h in
                guard let h else { return }
                target = nil
                if let id = WakeRelay.relayId, let relay = app.vault.host(id), relay.id != h.id {
                    start(h, via: relay)
                } else {
                    choosing = h
                }
            }
            .confirmationDialog("Aufwecken über …", isPresented: Binding(get: { choosing != nil }, set: { if !$0 { choosing = nil } }), presenting: choosing) { h in
                ForEach(WakeRelay.candidates(app, except: h.id)) { relay in
                    Button(relay.displayName) {
                        WakeRelay.relayId = relay.id
                        start(h, via: relay)
                    }
                }
                Button("Abbrechen", role: .cancel) {}
            } message: { _ in
                Text("Das Weckpaket kommt vom iPhone nicht ins Heimnetz – ein Rechner dort, der immer läuft, sendet es per SSH. Die Wahl gilt für dieses Gerät; ändern unter Einstellungen › Aufwecken.")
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
                                Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Nicht weiter warten")
                        }
                    }
                    .padding(.horizontal, 14).padding(.vertical, 9)
                    .background(.thinMaterial, in: Capsule())
                    .padding(.bottom, 24)
                }
            }
            .alert("Aufwecken", isPresented: Binding(get: { result != nil }, set: { if !$0 { result = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(result ?? "")
            }
    }

    private func start(_ h: Host, via relay: Host) {
        status = "Weckpaket wird gesendet …"
        running = true
        Task {
            let said = await WakeRelay.wake(h, via: relay, app: app)
            if said.hasPrefix("Weckpaket") {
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
        status = "Gesendet – warte auf \(h.displayName) …"
        let watch = Task { await WakeRelay.watch(h) }
        waiting = watch
        let seen = await watch.value
        waiting = nil
        running = false
        if let seen, !watch.isCancelled {
            result = sent.replacingOccurrences(of: " Ein Rechner braucht meist 10 bis 30 Sekunden, bis er antwortet.", with: "") + "\n\n" + seen
        } else {
            result = sent
        }
    }
}

extension View {
    func wakeFlow(_ target: Binding<Host?>) -> some View { modifier(WakeFlow(target: target)) }
}
