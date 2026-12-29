import Foundation
import SwiftUI
// Citadel's SSH handles are thread-safe in practice, but the package does not
// yet expose complete Swift 6 Sendable annotations for its PTY API.
@preconcurrency import Citadel
import NIOCore
import NIOSSH
import CryptoKit
import SwiftTerm

/// One SSH connection with a terminal. Output arriving before the screen is
/// shown is kept and replayed.
///
/// iOS suspends the app shortly after it leaves the screen and may take the
/// connection's socket away meanwhile (Apple TN2277). The session therefore
/// keeps the line busy while it can (`keepalive`), notices a lost connection
/// when the app comes back, and connects again by itself – without sending the
/// start command or waiting snippets a second time. A program that was running
/// only survives that if it runs in tmux on the server (`usesTmux`).
@MainActor
final class TerminalSession: ObservableObject, Identifiable {
    enum Status: Equatable {
        case needsPassword
        case connecting
        case connected
        /// The connection was lost without anyone asking for it; attempt n to
        /// get it back is running, or waits for the app to come to the front.
        case reconnecting(Int)
        case ended(String)
        case failed(String)
    }

    let id = UUID()
    let host: Host
    @Published var status: Status = .connecting
    @Published var title: String

    private weak var app: AppState?
    private var client: SSHClient?
    private var writer: TTYStdinWriter?
    private var task: Task<Void, Never>?
    private var retry: Task<Void, Never>?
    private var keepalive: Task<Void, Never>?
    /// Counts connections: the end of an earlier one must not touch the state.
    private var generation = 0
    /// The password typed for this session, kept in memory so a reconnect
    /// doesn't have to ask again. Never saved.
    private var lastPassword: String?
    /// The person chose "Trennen": stays disconnected.
    private var userClosed = false
    /// The host's start command has gone out; a reconnect must not repeat it.
    private var startupSent = false
    private var attempts = 0
    /// Lost while the app was in the background: reconnects when it is back.
    private var waitingForApp = false

    /// The terminal view belongs to the session, not to the screen: leaving the
    /// screen and coming back shows the same content, and output keeps arriving.
    private(set) var terminalView: TerminalView?
    private var pending: [UInt8] = []
    /// Commands waiting for the shell (a snippet sent before the session was up).
    private var queued: [String] = []
    /// Whether the connection has been started (by the screen or by a snippet).
    var isStarted: Bool { task != nil }
    private var cols = 80
    private var rows = 24

    /// Which tmux session on the server belongs to this tab: the first tab of a
    /// host is "rc-1", a second one "rc-2". Stable, so a reconnect – also after
    /// the app was closed – finds the same session again.
    let tmuxSlot: Int
    var tmuxName: String { "rc-\(tmuxSlot)" }
    var usesTmux: Bool { app?.usesTmux(host) ?? false }

    /// Still worth keeping the app awake for.
    var isLive: Bool {
        switch status {
        case .connected, .connecting, .reconnecting: return true
        default: return false
        }
    }

    init(host: Host, app: AppState) {
        self.host = host
        self.app = app
        self.title = host.displayName
        let used = Set(app.sessions.filter { $0.host.id == host.id }.map(\.tmuxSlot))
        tmuxSlot = (1...).first { !used.contains($0) } ?? 1
        // A stored password signs in without asking.
        status = (target.key == nil && host.password.isEmpty) ? .needsPassword : .connecting
    }

    /// Where to connect, after looking the address up in the ssh config.
    var target: (host: String, port: Int, user: String, key: StoredKey?) {
        Self.target(for: host, app: app)
    }

    /// The same for a host without a session (the file browser signs in with it).
    static func target(for host: Host, app: AppState?) -> (host: String, port: Int, user: String, key: StoredKey?) {
        let cfg = SSHConfig.resolve(host.address, in: app?.sshConfig ?? "")
        let address = cfg.hostName ?? host.address
        let port = (host.port != 22 && host.port != 0) ? host.port : (cfg.port ?? 22)
        let user = !host.username.isEmpty ? host.username : (cfg.user ?? "root")
        var keyName = host.keyName
        if keyName.isEmpty, let f = cfg.identityFile {
            keyName = f.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? ""
        }
        var key: StoredKey? = nil
        if keyName == "-" {
            key = nil // the host asks for a password
        } else if !keyName.isEmpty {
            key = app?.key(named: keyName)
        } else {
            key = app?.key(named: "id_ed25519") ?? app?.key(named: "id_rsa") ?? app?.keys.first
        }
        return (address, port, user, key)
    }

    func attach(_ view: TerminalView) {
        terminalView = view
        if !pending.isEmpty {
            view.feed(byteArray: pending[...])
            pending.removeAll()
        }
    }

    private func show(_ bytes: [UInt8]) {
        if let v = terminalView {
            v.feed(byteArray: bytes[...])
        } else {
            pending.append(contentsOf: bytes)
            if pending.count > 1_000_000 { pending.removeFirst(pending.count - 1_000_000) }
        }
    }

    private func note(_ text: String) {
        show(Array("\r\n\u{1b}[90m── \(text) ──\u{1b}[0m\r\n".utf8))
    }

    // MARK: Connecting

    /// Connects because the person asked for it (opening the tab, "Neu verbinden").
    func connect(password: String? = nil) {
        if let password { lastPassword = password }
        // Asked for after the session was over: a fresh shell, start command included.
        switch status {
        case .ended, .failed: startupSent = false
        default: break
        }
        userClosed = false
        waitingForApp = false
        attempts = 0
        start(reconnect: false)
    }

    private func start(reconnect: Bool) {
        retry?.cancel()
        task?.cancel()
        keepalive?.cancel()
        let old = client
        client = nil
        writer = nil
        if let old { Task { try? await old.close() } }
        generation += 1
        let gen = generation

        let t = target
        let password = lastPassword ?? (host.password.isEmpty ? nil : host.password)
        if t.key == nil && password == nil {
            // Nothing to sign in with: the screen asks.
            status = .needsPassword
            app?.sessionsChanged()
            return
        }
        status = reconnect ? .reconnecting(attempts) : .connecting
        note(reconnect ? tr("Verbinde neu mit \(t.user)@\(t.host):\(t.port) (Versuch \(attempts))", "Reconnecting to \(t.user)@\(t.host):\(t.port) (attempt \(attempts))")
                       : tr("Verbinde mit \(t.user)@\(t.host):\(t.port)", "Connecting to \(t.user)@\(t.host):\(t.port)"))
        let hostPattern = KnownHosts.pattern(host: t.host, port: t.port)
        // What is typed first: the start command (once per tab) and, if chosen,
        // the step into the tab's tmux session.
        let first = Self.firstLine(tmux: usesTmux ? tmuxName : nil, startup: startupSent ? "" : host.startupCommand)
        app?.sessionsChanged()
        task = Task { [weak self] in
            guard let self else { return }
            var wasUp = false
            do {
                let auth = try Self.authMethod(user: t.user, key: t.key, password: password)
                let client = try await NewServer.connect(self.host.displayName, pattern: hostPattern, learned: { [weak self] in
                    guard let self, self.generation == gen else { return }
                    self.note(tr("Neuer Server – Fingerabdruck gespeichert", "New server – fingerprint saved"))
                }) { check in
                    // Citadel's own reconnect only replaces the transport, not the
                    // terminal on it – the session does that itself (see `lost`).
                    try await SSHClient.connect(
                        host: t.host,
                        port: t.port,
                        authenticationMethod: auth,
                        hostKeyValidator: .custom(check),
                        reconnect: .never
                    )
                }
                guard self.generation == gen else {
                    try? await client.close()
                    return
                }
                self.client = client
                self.status = .connected
                self.attempts = 0
                if !reconnect { self.app?.noteStood(self.host) }
                wasUp = true
                if reconnect { self.note(tr("Wieder verbunden", "Reconnected")) }
                self.app?.sessionsChanged()
                self.startKeepalive(gen)
                let request = SSHChannelRequestEvent.PseudoTerminalRequest(
                    wantReply: true,
                    term: "xterm-256color",
                    terminalCharacterWidth: self.cols,
                    terminalRowHeight: self.rows,
                    terminalPixelWidth: 0,
                    terminalPixelHeight: 0,
                    terminalModes: .init([.ECHO: 1])
                )
                try await client.withPTY(request) { @Sendable inbound, outbound in
                    await self.setWriter(outbound, gen: gen)
                    if !first.isEmpty {
                        try await outbound.write(ByteBuffer(string: first + "\n"))
                    }
                    await self.startupWentOut(gen: gen)
                    for try await chunk in inbound {
                        switch chunk {
                        case .stdout(let buffer), .stderr(let buffer):
                            let bytes = Array(buffer.readableBytesView)
                            await self.show(bytes)
                        default:
                            break
                        }
                    }
                }
                try? await client.close()
                self.finished(gen: gen, error: nil, wasUp: true)
            } catch {
                self.finished(gen: gen, error: error, wasUp: wasUp)
            }
        }
    }

    /// The line typed into the fresh shell. With tmux: attach to the tab's
    /// session, creating it first – only then does the start command run, inside
    /// it. Without tmux on the server the plain shell stays, with a note.
    nonisolated static func firstLine(tmux: String?, startup: String) -> String {
        let startup = startup.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let name = tmux else { return startup }
        let q = { (s: String) in "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'" }
        var create = "tmux new-session -d -s \(name)"
        if !startup.isEmpty {
            create += "; tmux send-keys -t \(name) -l \(q(startup)); tmux send-keys -t \(name) Enter"
        }
        var line = " if command -v tmux >/dev/null 2>&1; then tmux has-session -t \(name) 2>/dev/null || { \(create); }; exec tmux attach-session -t \(name); "
        line += "else echo \(q(tr("tmux ist auf diesem Server nicht installiert – normale Sitzung.", "tmux is not installed on this server – normal session.")))"
        if !startup.isEmpty { line += "; \(startup)" }
        line += "; fi"
        return line
    }

    private func setWriter(_ w: TTYStdinWriter, gen: Int) {
        guard gen == generation else { return }
        writer = w
        Task { try? await w.changeSize(cols: cols, rows: rows, pixelWidth: 0, pixelHeight: 0) }
        if !queued.isEmpty {
            let commands = queued
            queued.removeAll()
            // A moment for the shell's prompt, then the waiting commands.
            Task {
                try? await Task.sleep(nanoseconds: 1_200_000_000)
                for c in commands { try? await w.write(ByteBuffer(string: c + "\r")) }
            }
        }
    }

    private func startupWentOut(gen: Int) {
        if gen == generation { startupSent = true }
    }

    /// The connection's task is over: by `exit`, by "Trennen", or because the
    /// connection broke.
    private func finished(gen: Int, error: Error?, wasUp: Bool) {
        guard gen == generation else { return }
        keepalive?.cancel()
        writer = nil
        client = nil
        defer { app?.sessionsChanged() }
        if userClosed { return }
        if let error {
            let text = Self.explain(error)
            // The first try, or something trying again can't mend: say so and stop.
            if (!wasUp && attempts == 0) || Self.isFinal(error) {
                status = .failed(text)
                note(text)
                return
            }
            lost(text)
        } else if (app?.isActive ?? true) && (app?.secondsSinceActive ?? 60) > 15 {
            // Ended in front of the person's eyes: `exit` or the server closed it.
            status = .ended(tr("Sitzung beendet", "Session ended"))
            note(tr("Sitzung beendet", "Session ended"))
        } else {
            // Ended while the app was away or just back: that was the system.
            lost(tr("Die Verbindung wurde im Hintergrund getrennt.", "The connection was closed in the background."))
        }
    }

    /// The connection is gone without anyone asking for it: get it back.
    private func lost(_ reason: String) {
        note(reason)
        attempts += 1
        guard attempts <= 6 else {
            let text = tr("Die Verbindung ließ sich nicht wiederherstellen. \(reason)", "The connection could not be restored. \(reason)")
            status = .failed(text)
            note(tr("Kein weiterer Versuch – oben „Neu verbinden“ wählen.", "No further attempts – choose “Reconnect” at the top."))
            return
        }
        status = .reconnecting(attempts)
        // In the background nothing can connect: wait for the app to come back.
        guard app?.isActive ?? true else {
            waitingForApp = true
            return
        }
        let gen = generation
        let wait = attempts == 1 ? 0.3 : min(pow(2.0, Double(attempts - 1)), 15)
        retry = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            guard let self, !Task.isCancelled, self.generation == gen, !self.userClosed else { return }
            self.start(reconnect: true)
        }
    }

    /// Noticed from outside the connection's task (keep-alive, coming back to the
    /// front) that the connection no longer works.
    private func connectionLost(gen: Int, _ reason: String) {
        guard gen == generation, !userClosed, status == .connected else { return }
        generation += 1 // the old task's end no longer counts
        task?.cancel()
        keepalive?.cancel()
        let c = client
        client = nil
        writer = nil
        Task { try? await c?.close() }
        lost(reason)
        app?.sessionsChanged()
    }

    /// Something small over the line at intervals, so routers and firewalls don't
    /// forget an idle connection, and a dead one is noticed. swift-nio-ssh has no
    /// `keepalive@openssh.com`; a window-size message with the unchanged size is
    /// the nearest thing: an encrypted SSH packet the server takes and ignores.
    private func startKeepalive(_ gen: Int) {
        keepalive?.cancel()
        let seconds = app?.keepaliveSeconds ?? 60
        guard seconds > 0 else { return }
        keepalive = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: UInt64(seconds) * 1_000_000_000)
                guard let self, !Task.isCancelled, self.generation == gen else { return }
                await self.probe(gen: gen)
            }
        }
    }

    private func probe(gen: Int) async {
        guard gen == generation, status == .connected else { return }
        if client?.isConnected == false {
            connectionLost(gen: gen, tr("Die Verbindung wurde getrennt.", "The connection was closed."))
            return
        }
        guard let w = writer else { return }
        do {
            try await w.changeSize(cols: cols, rows: rows, pixelWidth: 0, pixelHeight: 0)
        } catch {
            connectionLost(gen: gen, Self.explain(error))
        }
    }

    /// The app is in front again. A connection iOS closed meanwhile is found out
    /// now – not at the next key press – and replaced.
    func appBecameActive() {
        if waitingForApp {
            waitingForApp = false
            if !userClosed { start(reconnect: true) }
            return
        }
        guard status == .connected else { return }
        let gen = generation
        Task { await self.probe(gen: gen) }
    }

    // MARK: Using the session

    /// Runs a command in this session: now if the shell is there, otherwise as soon as it
    /// is – starting the connection if nobody has yet. A session that still needs its
    /// password keeps the command until it has been signed in.
    func run(_ command: String) {
        if writer != nil {
            send(text: command + "\r")
            return
        }
        queued.append(command)
        if task == nil && status == .connecting {
            connect(password: host.password.isEmpty ? nil : host.password)
        }
    }

    /// Keys from the terminal view. Nothing gets through while the app is locked:
    /// the lock screen covers the terminal, and a keyboard must not type blind.
    func send(_ bytes: [UInt8]) {
        guard let w = writer, app?.inputLocked != true else { return }
        Task { try? await w.write(ByteBuffer(bytes: bytes)) }
    }

    func send(text: String) {
        send(Array(text.utf8))
    }

    func resize(cols: Int, rows: Int) {
        guard cols > 0, rows > 0, cols != self.cols || rows != self.rows else { return }
        self.cols = cols
        self.rows = rows
        if let w = writer {
            Task { try? await w.changeSize(cols: cols, rows: rows, pixelWidth: 0, pixelHeight: 0) }
        }
    }

    /// "Trennen": closes the connection and leaves it closed. A tmux session on
    /// the server keeps running and is found again by the next connect.
    func disconnect() {
        userClosed = true
        waitingForApp = false
        retry?.cancel()
        task?.cancel()
        keepalive?.cancel()
        generation += 1
        let c = client
        client = nil
        writer = nil
        Task { try? await c?.close() }
        if isLive {
            status = .ended(tr("Getrennt", "Disconnected"))
            note(usesTmux ? tr("Getrennt – die tmux-Sitzung \(tmuxName) läuft auf dem Server weiter", "Disconnected – the tmux session \(tmuxName) keeps running on the server") : tr("Getrennt", "Disconnected"))
        }
        app?.sessionsChanged()
    }

    /// Ends the tab's tmux session on the server (and with it what runs in it).
    /// Asked over a channel of its own, so it works whatever the terminal shows.
    func endTmuxSession() {
        guard let c = client else { return }
        let name = tmuxName
        Task { _ = try? await c.executeCommand("tmux kill-session -t \(name)") }
    }

    nonisolated static func authMethod(user: String, key: StoredKey?, password: String?) throws -> SSHAuthenticationMethod {
        if let key {
            if key.kind == "ssh-ed25519" {
                return .ed25519(username: user, privateKey: try Curve25519.Signing.PrivateKey(sshEd25519: key.privateKey))
            }
            if key.kind == "ssh-rsa" {
                return .rsa(username: user, privateKey: try Insecure.RSA.PrivateKey(sshRsa: key.privateKey))
            }
            throw SessionError.unsupportedKey(key.kind)
        }
        return .passwordBased(username: user, password: password ?? "")
    }

    /// Trying again can't help with these.
    nonisolated private static func isFinal(_ error: Error) -> Bool {
        if error is SessionError { return true }
        return String(describing: error).lowercased().contains("auth")
    }

    nonisolated static func explain(_ error: Error) -> String {
        if let e = error as? SessionError { return e.text }
        // SwiftNIO's errors read "NIOCore.ChannelError error 6" when shown as they
        // are. Number 6 is `alreadyClosed` (swift-nio 2.105): the connection had
        // been closed before the app used it again – typically by iOS, which takes
        // a suspended app's sockets away.
        if let e = error as? ChannelError {
            switch e {
            case .alreadyClosed, .ioOnClosedChannel, .eof, .inputClosed, .outputClosed:
                return tr("Die Verbindung war bereits geschlossen – iOS trennt sie, wenn die App länger im Hintergrund ist, oder das Netz hat gewechselt.", "The connection was already closed – iOS ends it when the app is in the background for a while, or the network changed.")
            case .connectTimeout:
                return tr("Der Server antwortet nicht.", "The server is not responding.")
            default:
                break
            }
        }
        // "NIOCore.IOError error 1" says nothing either; the system's error number does.
        if let e = error as? IOError {
            switch e.errnoCode {
            case ECONNREFUSED:
                return tr("Der Server lehnt die Verbindung ab.", "The server refuses the connection.")
            case ECONNRESET, EPIPE, ENOTCONN:
                return tr("Der Server hat die Verbindung beendet – am Port antwortet womöglich kein SSH-Dienst.", "The server ended the connection – there may be no SSH service on that port.")
            case ETIMEDOUT:
                return tr("Der Server antwortet nicht.", "The server is not responding.")
            case EHOSTUNREACH, ENETUNREACH, ENETDOWN, EHOSTDOWN:
                return tr("Kein Netz zum Server.", "No network route to the server.")
            default:
                break
            }
        }
        let s = String(describing: error).lowercased()
        if s.contains("auth") { return tr("Anmeldung abgelehnt – Schlüssel oder Passwort stimmt nicht.", "Login rejected – key or password is incorrect.") }
        if s.contains("refused") { return tr("Der Server lehnt die Verbindung ab.", "The server refuses the connection.") }
        if s.contains("timeout") || s.contains("timed out") { return tr("Der Server antwortet nicht.", "The server is not responding.") }
        if s.contains("resolve") || s.contains("nodename") { return tr("Der Servername wurde nicht gefunden.", "The server name was not found.") }
        if s.contains("unreachable") || s.contains("network is down") || s.contains("no route") {
            return tr("Kein Netz zum Server.", "No network route to the server.")
        }
        return tr("Verbindung fehlgeschlagen: \(error.localizedDescription)", "Connection failed: \(error.localizedDescription)")
    }
}

enum SessionError: LocalizedError {
    case unsupportedKey(String)
    case hostKeyChanged
    case hostKeyUnknown
    /// Asked, and not confirmed (or nobody answered).
    case hostKeyDeclined

    var errorDescription: String? { text }

    var text: String {
        switch self {
        case .unsupportedKey(let k): return tr("Schlüsseltyp \(k) wird auf iOS noch nicht unterstützt (Ed25519 und RSA gehen).", "Key type \(k) is not supported on iOS yet (Ed25519 and RSA work).")
        case .hostKeyUnknown: return tr("Der Server ist noch nicht bekannt. Einmal im Terminal verbinden, dann geht es auch hier.", "The server is not known yet. Connect once in the terminal, then it works here too.")
        case .hostKeyDeclined: return tr("Der Server wurde nicht bestätigt – es wurde nichts angemeldet.", "The server was not confirmed – nothing was signed in.")
        case .hostKeyChanged: return tr("WARNUNG: Der Server hat sich verändert (anderer Fingerabdruck). Verbindung abgebrochen.", "WARNING: The server has changed (different fingerprint). Connection aborted.")
        }
    }
}

/// Checks the server against known_hosts: known → go on, changed → refuse (that's what
/// protects against someone in between), new → refuse as well. Whoever connects sees in
/// `question` that the server was only new, and may ask about it (`NewServer.connect`).
final class HostKeyCheck: NIOSSHClientServerAuthenticationDelegate, @unchecked Sendable {
    let pattern: String
    let known: String
    /// Someone is there to be asked; otherwise a new server is just refused.
    let ask: Bool
    private let lock = NSLock()
    private var new: HostKeyQuestion?

    /// The key the server showed, if that is all that kept the connection from being made.
    var question: HostKeyQuestion? { lock.withLock { new } }

    init(pattern: String, known: String, ask: Bool = false) {
        self.pattern = pattern
        self.known = known
        self.ask = ask
    }

    func validateHostKey(hostKey: NIOSSHPublicKey, validationCompletePromise: EventLoopPromise<Void>) {
        let key = String(openSSHPublicKey: hostKey)
        switch KnownHosts.check(known, host: pattern, key: key) {
        case .match:
            validationCompletePromise.succeed(())
        case .unknown:
            if ask { lock.withLock { new = HostKeyQuestion(pattern: pattern, key: key, otherKind: KnownHosts.knows(known, host: pattern)) } }
            validationCompletePromise.fail(SessionError.hostKeyUnknown)
        case .mismatch:
            validationCompletePromise.fail(SessionError.hostKeyChanged)
        }
    }
}
