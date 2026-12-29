import SwiftUI
import UIKit

// A server that shows its key for the first time: what the person gets to see and answer,
// for the terminal, the files and the wake host alike.
//
// The connection doesn't wait for the answer. It is refused – nothing was signed in – and
// made again once the server is confirmed: a server and the SSH library both give up on a
// sign-in after seconds, while looking a fingerprint up takes minutes.

struct HostKeyQuestion: Identifiable, Equatable, Sendable {
    /// The name known_hosts uses for the server, and its key ("type base64").
    let pattern: String
    let key: String
    /// The server is known, but by a key of another kind.
    let otherKind: Bool
    /// The host's name in the list.
    var name = ""

    var id: String { line }
    /// The line for known_hosts.
    var line: String { "\(pattern) \(key)" }

    /// As `ssh` and `ssh-keygen -l` write it.
    var fingerprint: String { KeyMarks.fingerprint(key) }

    /// "ED25519", "ECDSA", "RSA" – the word ssh uses.
    var kind: String {
        let type = key.split(separator: " ").first.map(String.init) ?? ""
        if type.hasPrefix("ecdsa-") { return "ECDSA" }
        return (type.hasPrefix("ssh-") ? String(type.dropFirst(4)) : type).uppercased()
    }

    /// Address and port, also where the port is the usual one.
    var place: String {
        if pattern.hasPrefix("["), let end = pattern.lastIndex(of: "]") {
            let host = pattern[pattern.index(after: pattern.startIndex)..<end]
            return (host.contains(":") ? "[\(host)]" : String(host)) + pattern[pattern.index(after: end)...]
        }
        return (pattern.contains(":") ? "[\(pattern)]" : pattern) + ":22"
    }

    /// Where the server itself keeps this key.
    var file: String { "/etc/ssh/ssh_host_\(kind.lowercased())_key.pub" }
}

/// Holds the questions until they are answered. Each connection that waits is answered
/// exactly once: by the person, by the time limit, or because it was given up. Several
/// connections to the same server share one question.
@MainActor
final class HostKeyDesk {
    static let shared = HostKeyDesk()

    private struct Open {
        let question: HostKeyQuestion
        var waiting: [UUID: CheckedContinuation<Bool, Never>] = [:]
        var limit: Task<Void, Never>?
    }

    private var open: [Open] = []
    private let limit: Duration
    /// Called when another question is up, or none any more.
    var changed: (() -> Void)?

    init(limit: Duration = .seconds(300)) {
        self.limit = limit
    }

    /// The one to show.
    var current: HostKeyQuestion? { open.first?.question }

    func ask(_ q: HostKeyQuestion) async -> Bool {
        let me = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { c in
                if Task.isCancelled { c.resume(returning: false) } else { join(q, me, c) }
            }
        } onCancel: {
            Task { @MainActor in self.leave(me) }
        }
    }

    private func join(_ q: HostKeyQuestion, _ me: UUID, _ c: CheckedContinuation<Bool, Never>) {
        if let i = open.firstIndex(where: { $0.question.id == q.id }) {
            open[i].waiting[me] = c
            return
        }
        var new = Open(question: q, waiting: [me: c])
        new.limit = Task { [weak self, limit] in
            try? await Task.sleep(for: limit)
            if !Task.isCancelled { self?.answer(q.id, false) }
        }
        open.append(new)
        if open.count == 1 { changed?() }
    }

    /// The connection was given up (its tab closed). The question goes with the last one.
    private func leave(_ me: UUID) {
        guard let i = open.firstIndex(where: { $0.waiting[me] != nil }), let c = open[i].waiting.removeValue(forKey: me) else { return }
        c.resume(returning: false)
        if open[i].waiting.isEmpty { answer(open[i].question.id, false) }
    }

    func answer(_ id: String, _ yes: Bool) {
        guard let i = open.firstIndex(where: { $0.question.id == id }) else { return }
        let done = open.remove(at: i)
        done.limit?.cancel()
        for c in done.waiting.values { c.resume(returning: yes) }
        if i == 0 { changed?() }
    }
}

/// Connecting where a server may be new.
enum NewServer {
    /// Runs `connect` with a check of the server's key. Is the key new, the person is asked
    /// (or it is taken, where the settings say so) and `connect` runs once more.
    /// `learned`: the server was new and is remembered now.
    @MainActor
    static func connect<T>(_ name: String, pattern: String, learned: () -> Void = {}, _ connect: (HostKeyCheck) async throws -> T) async throws -> T {
        for _ in 0..<3 {
            let check = HostKeyCheck(pattern: pattern, known: AppState.current?.knownHosts ?? "", ask: true)
            do {
                return try await connect(check)
            } catch {
                guard var q = check.question else { throw error }
                q.name = name
                if try await settle(q) { learned() }
            }
        }
        throw SessionError.hostKeyDeclined // another key every time
    }

    /// Takes the server's key in if that is wanted. False: it is known already.
    @MainActor
    static func settle(_ q: HostKeyQuestion) async throws -> Bool {
        guard let app = AppState.current else { throw SessionError.hostKeyUnknown }
        func known() throws -> Bool {
            switch KnownHosts.check(app.knownHosts, host: q.pattern, key: q.key) {
            case .match: return true
            case .mismatch: throw SessionError.hostKeyChanged
            case .unknown: return false
            }
        }
        // Another tab may have asked for it meanwhile.
        if try known() { return false }
        // A key of another kind than the one remembered is never taken without a question.
        if !app.vault.safety.acceptsNewServers || q.otherKind {
            guard await HostKeyDesk.shared.ask(q) else { throw SessionError.hostKeyDeclined }
            if try known() { return false }
        }
        app.learnHostKey(q.line)
        return true
    }
}

/// The question in a window of its own: above terminals, sheets and full screens, below the
/// lock screen (AppLock.swift).
@MainActor
final class HostKeyWindow {
    private var window: UIWindow?
    private var before: UIWindow?

    init() {
        HostKeyDesk.shared.changed = { [weak self] in self?.update() }
    }

    /// `locked`: the keys belong to the lock screen; the window waits under it.
    func update(locked: Bool? = nil) {
        let locked = locked ?? (AppState.current?.inputLocked ?? false)
        guard let q = HostKeyDesk.shared.current else {
            guard let w = window else { return }
            let had = w.isKeyWindow
            w.isHidden = true
            window = nil
            if had { before?.makeKey() }
            before = nil
            return
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard let scene = scenes.first(where: { $0.activationState == .foregroundActive }) ?? scenes.first else { return }
        let w = window ?? UIWindow(windowScene: scene)
        if window == nil {
            w.windowLevel = .alert
            w.overrideUserInterfaceStyle = .dark
            w.backgroundColor = .clear
            window = w
            before = scene.windows.first { $0.isKeyWindow && $0 !== w }
            before?.endEditing(true)
        }
        let c = UIHostingController(rootView: HostKeyPanel(question: q).environment(\.locale, Language.locale).tint(Haus.mint))
        c.view.backgroundColor = .clear
        w.rootViewController = c
        w.isHidden = false
        if !locked { w.makeKey() }
    }
}

struct HostKeyPanel: View {
    let question: HostKeyQuestion

    var body: some View {
        ZStack {
            Color.black.opacity(0.6).ignoresSafeArea()
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(spacing: 10) {
                        Image(systemName: question.otherKind ? "exclamationmark.shield.fill" : "checkmark.shield")
                            .font(.title2).foregroundStyle(question.otherKind ? Haus.gelb : Haus.mint)
                            .accessibilityHidden(true)
                        Text(question.otherKind ? tr("Server mit neuem Schlüssel", "Server with a new key") : tr("Neuer Server", "New server")).font(.title3.weight(.semibold))
                    }
                    Text(question.otherKind
                         ? tr("Dieser Server ist bekannt, zeigt jetzt aber einen Schlüssel anderer Art. Das kommt nach einer Neuinstallation oder Umstellung vor – oder wenn sich etwas dazwischengeschoben hat.", "This server is known, but now shows a key of another kind. This happens after a reinstallation or a change of settings – or when something has placed itself in between.")
                         : tr("Dieses Gerät verbindet sich zum ersten Mal mit diesem Server. Stimmt der Fingerabdruck mit dem überein, den der Server selbst nennt?", "This device is connecting to this server for the first time. Does the fingerprint match the one the server itself gives?"))
                        .foregroundStyle(Haus.leise)
                        .fixedSize(horizontal: false, vertical: true)
                    VStack(alignment: .leading, spacing: 10) {
                        row("Server", question.name.isEmpty || question.place.hasPrefix(question.name + ":") ? question.place : "\(question.name)\n\(question.place)")
                        row(tr("Schlüsselart", "Key type"), question.kind)
                        row(tr("Fingerabdruck", "Fingerprint"), question.fingerprint, mono: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background { RoundedRectangle(cornerRadius: 12).fill(Haus.flaeche).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Haus.linie)) }
                    VStack(alignment: .leading, spacing: 3) {
                        Text(tr("Am Server selbst zeigt ihn:", "On the server itself, this shows it:")).font(.footnote).foregroundStyle(Haus.leise)
                        Text(verbatim: "ssh-keygen -lf \(question.file)").font(.footnote.monospaced())
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Button(tr("Vertrauen und verbinden", "Trust and connect")) { HostKeyDesk.shared.answer(question.id, true) }
                        .buttonStyle(question.otherKind ? .nebenBreit : .hauptBreit)
                        .padding(.top, 4)
                    Button(tr("Abbrechen", "Cancel")) { HostKeyDesk.shared.answer(question.id, false) }
                        .buttonStyle(question.otherKind ? .hauptBreit : .nebenBreit)
                        .keyboardShortcut(.cancelAction)
                }
                .foregroundStyle(Haus.text)
                .padding(20)
                .background { RoundedRectangle(cornerRadius: 20).fill(Haus.karte).overlay(RoundedRectangle(cornerRadius: 20).strokeBorder(Haus.linie)) }
                .frame(maxWidth: 480)
                .padding(16)
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
            .defaultScrollAnchor(.center, for: .alignment)
        }
        .accessibilityAddTraits(.isModal)
    }

    private func row(_ name: String, _ value: String, mono: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name).font(.footnote).foregroundStyle(Haus.leise)
            Text(verbatim: Self.unhyphenated(value)).font(mono ? .callout.monospaced() : .body)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
        .accessibilityValue(value)
        .contextMenu { Button(tr("Kopieren", "Copy"), systemImage: "doc.on.doc") { UIPasteboard.general.string = value } }
    }

    /// May be broken after any character. Otherwise the system puts a hyphen where it breaks
    /// a long word, and that would look like a part of the fingerprint.
    private static func unhyphenated(_ s: String) -> String {
        s.map(String.init).joined(separator: "\u{200B}")
    }
}
