import Foundation
import SwiftUI
@preconcurrency import Citadel
import NIOCore

// Runs one command on a host over SSH in the background and hands back what came of it:
// exit code and output. For what needs no terminal – putting a machine to sleep, the
// maintenance look, one snippet on several hosts. The same rules as src/sshrun.rs in the
// Windows/Mac app; above all it never accepts a new host key.

struct SSHOutcome: Sendable {
    /// nil: the command didn't run or was given up on; `trouble` says why.
    var code: Int?
    var out = ""
    /// The output was longer than what is kept.
    var cut = false
    var trouble: String?
    /// The sign-in stood and the command was sent, whatever came after.
    var sent = false

    var ok: Bool { code == 0 && trouble == nil }
}

enum SSHRun {
    /// More than this of an output isn't kept.
    static let keep = 256 * 1024
    static let signInSeconds = 15.0

    /// Runs `command` on the host, at most `limit` seconds after the sign-in.
    @MainActor static func run(_ command: String, on h: Host, app: AppState, limit: Double) async -> SSHOutcome {
        guard h.ssh, !h.address.trimmingCharacters(in: .whitespaces).isEmpty else {
            return SSHOutcome(trouble: tr("Für diesen Host ist kein SSH eingerichtet.", "SSH is not set up for this host."))
        }
        guard h.jumpHost.trimmingCharacters(in: .whitespaces).isEmpty else {
            return SSHOutcome(trouble: tr("Über einen Sprung-Host geht das nur am PC und am Mac.", "Through a jump host this only works on PC and Mac."))
        }
        let (one, why) = await Tresor.shared.filled(h, .ssh, app: app, byItself: true)
        guard let h = one else { return SSHOutcome(trouble: tr("Vaultwarden ist gesperrt.", "Vaultwarden is locked.")) }
        if let why { return SSHOutcome(trouble: why) }
        let password = h.password.isEmpty ? nil : h.password
        let way = await Reach.route(h, kind: .ssh, sshConfig: app.sshConfig).host
        let t = TerminalSession.target(for: way, app: app)
        if t.key == nil && password == nil {
            return SSHOutcome(trouble: tr("Weder ein SSH-Schlüssel noch ein Kennwort ist hinterlegt.", "Neither an SSH key nor a password is saved."))
        }
        // A knock with a firm limit first: a connection that is dropped silently would
        // keep the sign-in waiting for over a minute.
        guard await Reach.knock(t.host, t.port, timeout: 4).answers else {
            return SSHOutcome(trouble: tr("Der Server antwortet nicht.", "The server is not responding."))
        }
        let pattern = KnownHosts.pattern(host: t.host, port: t.port)
        return await go(command, host: t.host, port: t.port, user: t.user, key: t.key, password: password, pattern: pattern, known: app.knownHosts, limit: limit)
    }

    private nonisolated static func go(_ command: String, host: String, port: Int, user: String, key: StoredKey?, password: String?,
                                       pattern: String, known: String, limit: Double) async -> SSHOutcome {
        let kept = Kept()
        let halt = Halt()
        return await withTaskCancellationHandler {
        await withCheckedContinuation { (done: CheckedContinuation<SSHOutcome, Never>) in
            let once = OnceFlag()
            let finish: @Sendable (SSHOutcome) -> Void = { o in if once.first() { done.resume(returning: o) } }
            let work = Task {
                do {
                    let check = HostKeyCheck(pattern: pattern, known: known, refuseNew: true, onNew: { _ in })
                    let auth = try TerminalSession.authMethod(user: user, key: key, password: password)
                    let client = try await SSHClient.connect(host: host, port: port, authenticationMethod: auth, hostKeyValidator: .custom(check), reconnect: .never)
                    kept.start()
                    var code: Int? = 0
                    var trouble: String?
                    do {
                        for try await part in try await client.executeCommandStream(command) {
                            switch part {
                            case .stdout(let b), .stderr(let b): kept.add(b)
                            }
                        }
                    } catch let e as SSHClient.CommandFailed {
                        code = e.exitCode
                    } catch {
                        code = nil
                        trouble = TerminalSession.explain(error)
                    }
                    finish(kept.outcome(code, trouble))
                    try? await client.close()
                } catch {
                    finish(SSHOutcome(trouble: TerminalSession.explain(error)))
                }
            }
            Task {
                // The sign-in has its own limit; the command's runs from when it began.
                try? await Task.sleep(for: .seconds(signInSeconds))
                if !kept.started {
                    finish(SSHOutcome(trouble: tr("Anmeldung ohne Antwort.", "No response to the login.")))
                } else {
                    try? await Task.sleep(for: .seconds(max(0, limit - signInSeconds)))
                    finish(kept.outcome(nil, tr("Nicht rechtzeitig fertig geworden.", "Did not finish in time.")))
                }
                work.cancel()
            }
            // Given up by whoever asked: the connection goes, what came so far stays.
            halt.set {
                finish(kept.outcome(nil, tr("abgebrochen", "stopped")))
                work.cancel()
            }
        }
        } onCancel: {
            halt.pull()
        }
    }

    /// What to do when the asking task is cancelled; also if that was before it was known.
    private final class Halt: @unchecked Sendable {
        private let lock = NSLock()
        private var action: (@Sendable () -> Void)?
        private var pulled = false

        func set(_ a: @escaping @Sendable () -> Void) {
            let now = lock.withLock { () -> Bool in action = a; return pulled }
            if now { a() }
        }

        func pull() {
            let a = lock.withLock { () -> (@Sendable () -> Void)? in pulled = true; return action }
            a?()
        }
    }

    /// Collects the output from another task.
    private final class Kept: @unchecked Sendable {
        private let lock = NSLock()
        private var bytes = Data()
        private var cut = false
        private var began = false

        var started: Bool { lock.withLock { began } }
        func start() { lock.withLock { began = true } }

        func add(_ b: ByteBuffer) {
            lock.withLock {
                let room = max(0, SSHRun.keep - bytes.count)
                bytes.append(contentsOf: b.readableBytesView.prefix(room))
                if b.readableBytes > room { cut = true }
            }
        }

        func outcome(_ code: Int?, _ trouble: String?) -> SSHOutcome {
            lock.withLock { SSHOutcome(code: code, out: SSHRun.plain(String(decoding: bytes, as: UTF8.self)), cut: cut, trouble: trouble, sent: began) }
        }
    }

    /// Text without the colour and cursor codes programs write into a terminal; of a
    /// progress bar only its last state.
    nonisolated static func plain(_ text: String) -> String {
        var s = text.replacingOccurrences(of: "\r\n", with: "\n")
        for pattern in ["\u{1B}\\[[0-?]*[ -/]*[@-~]", "\u{1B}\\][^\u{07}\u{1B}]*(\u{07}|\u{1B}\\\\)", "\u{1B}."] {
            s = s.replacingOccurrences(of: pattern, with: "", options: .regularExpression)
        }
        s = s.split(separator: "\n", omittingEmptySubsequences: false).map { line in
            line.split(separator: "\r").last.map(String.init) ?? ""
        }.joined(separator: "\n")
        return String(String.UnicodeScalarView(s.unicodeScalars.filter { $0 == "\n" || $0 == "\t" || $0.properties.generalCategory != .control }))
    }
}

extension Upkeep {
    /// The maintenance look at a host whose SSH port answers. The second value says why
    /// nothing came of it.
    @MainActor static func look(_ h: Host, app: AppState) async -> (Upkeep?, String) {
        let windows = h.kind == "windows"
        var o = await SSHRun.run(windows ? powershell : posix, on: h, app: app, limit: 40)
        // Not said to be a Windows machine, but it doesn't know "sh": then it is one.
        if !windows, let code = o.code, code != 0, !o.out.contains("rc2=1") {
            o = await SSHRun.run(powershell, on: h, app: app, limit: 40)
        }
        if let u = parse(o.out) { return (u, "") }
        return (nil, o.trouble ?? tr("Das Gerät versteht die Abfrage nicht (kein Linux, macOS oder Windows mit Shell)", "The device does not understand the query (no Linux, macOS or Windows with a shell)"))
    }
}

/// Putting a machine to sleep with the host's own command (`Host.sleepCommand`).
enum Sleeper {
    /// The host says how it is put to sleep, and there is SSH to say it.
    static func can(_ h: Host) -> Bool {
        h.ssh && !h.sleepCommand.trimmingCharacters(in: .whitespaces).isEmpty
    }

    /// An example for the editor's field, by the kind of machine.
    static func example(_ kind: String) -> String {
        switch kind {
        case "windows": return tr("schtasks /run /tn \"Schlafen\"", "schtasks /run /tn \"Sleep\"")
        case "mac": return "pmset sleepnow"
        default: return "sudo systemctl suspend"
        }
    }

    /// Runs the command and looks whether the machine really went quiet; what to say.
    @MainActor static func putToSleep(_ h: Host, app: AppState) async -> String {
        if let why = await send(h, app: app) { return why }
        return await settled(h, app: app)
    }

    /// Runs the command; nil when the machine took it, otherwise what is wrong.
    @MainActor static func send(_ h: Host, app: AppState) async -> String? {
        let name = h.displayName
        app.vault.log(name, h.subtitle, tr("Schlafen legen", "Put to sleep"))
        app.save()
        let o = await SSHRun.run(h.sleepCommand.trimmingCharacters(in: .whitespaces), on: h, app: app, limit: 20)
        // A machine that falls asleep takes the connection with it: once the command was
        // sent, a broken line is no failure. An exit code other than 0 is.
        if !o.sent, let why = o.trouble { return tr("\(name) schläft nicht: \(why)", "\(name) is not asleep: \(why)") }
        if let code = o.code, code != 0 {
            let last = o.out.split(separator: "\n").last.map(String.init) ?? ""
            return tr("\(name) schläft nicht: mit Fehler \(code) beendet. \(last)", "\(name) is not asleep: ended with error \(code). \(last)")
        }
        return nil
    }

    @MainActor private static func settled(_ h: Host, app: AppState) async -> String {
        let name = h.displayName
        let t = TerminalSession.target(for: h, app: app)
        let end = Date().addingTimeInterval(45)
        var quiet = 0
        while quiet < 2 && Date() < end {
            try? await Task.sleep(for: .seconds(1))
            quiet = await Reach.knock(t.host, t.port, timeout: 1.5).answers ? 0 : quiet + 1
        }
        return quiet >= 2
            ? tr("\(name) schläft.", "\(name) is asleep.")
            : tr("\(name) hat den Befehl angenommen, antwortet aber weiter. Hält ihn etwas wach, etwa eine laufende Sicherung?", "\(name) accepted the command but still responds. Is something keeping it awake, such as a running backup?")
    }
}

/// "Schlafen legen": asks, runs the host's command, says what came of it. It also asks by
/// itself once a machine this app woke has been left again (`busy` turns false).
struct SleepFlow: ViewModifier {
    @EnvironmentObject var app: AppState
    /// The machine that was woken for a connection.
    @Binding var woken: UInt64?
    /// Chosen by hand.
    @Binding var chosen: Host?
    /// Something is open that may go to the woken machine.
    let busy: Bool
    @State private var asking: Host?
    @State private var left = false
    @State private var running: String?
    @State private var result: String?

    func body(content: Content) -> some View {
        content
            .onChange(of: busy) { _, now in
                guard !now, let id = woken else { return }
                woken = nil
                guard let h = app.vault.host(id), Sleeper.can(h) else { return }
                Task {
                    // After the screen that was just closed has gone: two at once would drop one.
                    try? await Task.sleep(for: .milliseconds(700))
                    left = true
                    asking = h
                }
            }
            .onChange(of: chosen) { _, h in
                guard let h else { return }
                chosen = nil
                left = false
                asking = h
            }
            .alert(left ? tr("Wieder schlafen legen?", "Put back to sleep?") : tr("Schlafen legen?", "Put to sleep?"),
                   isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }), presenting: asking) { h in
                Button(tr("Schlafen legen", "Put to sleep")) { go(h) }
                Button(left ? tr("Wach lassen", "Leave awake") : tr("Abbrechen", "Cancel"), role: .cancel) {}
            } message: { h in
                Text(left
                     ? tr("„\(h.displayName)“ wurde für diese Verbindung geweckt.", "“\(h.displayName)” was woken for this connection.")
                     : tr("„\(h.displayName)“ geht in den Ruhezustand. Offene Verbindungen dorthin brechen ab.", "“\(h.displayName)” goes to sleep. Open connections to it break off."))
            }
            .overlay(alignment: .bottom) {
                if let running {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text(running).font(.footnote)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 9)
                    .background(.thinMaterial, in: Capsule())
                    .padding(.bottom, 24)
                }
            }
            .alert(tr("Schlafen legen", "Put to sleep"), isPresented: Binding(get: { result != nil }, set: { if !$0 { result = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(result ?? "")
            }
    }

    private func go(_ h: Host) {
        running = tr("\(h.displayName) wird schlafen gelegt …", "Putting \(h.displayName) to sleep …")
        Task {
            let said = await Sleeper.putToSleep(h, app: app)
            running = nil
            result = said
        }
    }
}
