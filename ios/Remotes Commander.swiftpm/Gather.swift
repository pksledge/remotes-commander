import SwiftUI
import UIKit

// One command on several hosts, the answers in one list: a snippet runs on every ticked
// host in the background (SSHRun.swift), and instead of a session each there is one row
// each. For commands that finish by themselves; what asks something or keeps drawing
// needs a session. The same as src/gather.rs in the Windows/Mac app.

enum GatherState: Equatable {
    case waiting
    case running(Date)
    case done(out: String, cut: Bool, trouble: String?, seconds: Int)

    var isDone: Bool { if case .done = self { return true } else { return false } }
    var isFine: Bool { if case .done(_, _, nil, _) = self { return true } else { return false } }

    var zustand: HausZustand { !isDone ? .grau : isFine ? .gruen : .rot }

    /// The line that stands for the answer.
    var line: String {
        switch self {
        case .waiting: return tr("wartet …", "waiting …")
        case .running: return tr("läuft …", "running …")
        case .done(_, _, let t?, _): return t
        case .done(let out, _, nil, _):
            let last = out.split(separator: "\n").last { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
            return last.map { $0.trimmingCharacters(in: .whitespaces) } ?? tr("ohne Ausgabe", "no output")
        }
    }
}

@MainActor
final class GatherModel: ObservableObject {
    let command: String
    let hosts: [Host]
    @Published private(set) var states: [UInt64: GatherState] = [:]
    private var work: Task<Void, Never>?

    /// How many hosts at the same time.
    static let atOnce = 6
    /// Installing updates takes its time; what takes longer belongs in a session.
    static let limit = 15.0 * 60

    init(command: String, hosts: [Host]) {
        self.command = command
        self.hosts = hosts
    }

    var done: Bool { hosts.allSatisfy { state($0).isDone } }
    var fine: Int { hosts.filter { state($0).isFine }.count }
    var troubled: Int { hosts.filter { state($0).isDone && !state($0).isFine }.count }
    func state(_ h: Host) -> GatherState { states[h.id] ?? .waiting }

    func start(_ app: AppState) {
        work?.cancel()
        states = [:]
        if ProcessInfo.processInfo.arguments.contains("--vorschau-beispiele") { return pretend() }
        for h in hosts { app.vault.log(h.displayName, h.subtitle, tr("Befehl in der Ergebnisliste", "Command in the result list")) }
        app.save()
        let (hosts, command) = (hosts, command)
        work = Task { [weak self] in
            await withTaskGroup(of: Void.self) { group in
                var rest = hosts.makeIterator()
                for _ in 0..<Self.atOnce {
                    guard let h = rest.next() else { break }
                    group.addTask { await self?.ask(h, command, app) }
                }
                for await _ in group {
                    if let h = rest.next() { group.addTask { await self?.ask(h, command, app) } }
                }
            }
        }
    }

    func stop() { work?.cancel() }

    private func ask(_ h: Host, _ command: String, _ app: AppState) async {
        if Task.isCancelled {
            states[h.id] = .done(out: "", cut: false, trouble: tr("nicht mehr gestartet", "not started any more"), seconds: 0)
            return
        }
        let since = Date()
        states[h.id] = .running(since)
        var o = await SSHRun.run(command, on: h, app: app, limit: Self.limit)
        o.out = Self.withoutAptNote(o.out)
        var why = o.trouble
        if Task.isCancelled { why = tr("abgebrochen", "stopped") }
        if why == nil, let code = o.code, code != 0 {
            let last = o.out.split(separator: "\n").last.map { ": \($0.trimmingCharacters(in: .whitespaces))" } ?? ""
            why = tr("mit Fehler \(code) beendet\(last)", "ended with error \(code)\(last)")
        }
        states[h.id] = .done(out: o.out.trimmingCharacters(in: .newlines), cut: o.cut, trouble: why, seconds: Int(Date().timeIntervalSince(since)))
    }

    /// `apt` tells every script that its output may change some day. That note stood in place
    /// of the line that says what was done: only it goes, with the blank lines around it.
    /// (The same as `without_apt_note` in src/gather.rs.)
    nonisolated static func withoutAptNote(_ text: String) -> String {
        let empty = { (l: Substring) in l.allSatisfy(\.isWhitespace) }
        let isNote = { (l: Substring) in
            let t = l.trimmingCharacters(in: .whitespaces)
            return t.hasPrefix("WARNING: ") && t.hasSuffix("does not have a stable CLI interface. Use with caution in scripts.")
        }
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
        guard lines.contains(where: isNote) else { return text }
        var kept: [Substring] = []
        var afterNote = false
        for l in lines {
            if isNote(l) {
                while let k = kept.last, empty(k) { kept.removeLast() }
                afterNote = true
            } else if !(afterNote && empty(l)) {
                afterNote = false
                kept.append(l)
            }
        }
        return kept.joined(separator: "\n")
    }

    /// The preview's answers: made up, nothing touches the network.
    private func pretend() {
        for (n, h) in hosts.enumerated() {
            let used = 21 + n * 11
            states[h.id] = n == 2
                ? .done(out: "sh: 1: uptime: not found", cut: false, trouble: tr("mit Fehler 127 beendet: sh: 1: uptime: not found", "ended with error 127: sh: 1: uptime: not found"), seconds: 1)
                : .done(out: "Filesystem      Size  Used Avail Use% Mounted on\n/dev/sda1       100G   \(used)G   \(100 - used)G  \(used)% /\nup \(n + 2) weeks, \((n * 3) % 5 + 2) days", cut: false, trouble: nil, seconds: 1)
        }
    }

    /// Everything as text, for the clipboard.
    var text: String {
        var s = "$ \(command.trimmingCharacters(in: .whitespacesAndNewlines))\n"
        for h in hosts {
            s += "\n── \(h.displayName) ──\n"
            if case .done(let out, _, let trouble, _) = state(h) {
                if !out.isEmpty { s += out + "\n" }
                if let trouble { s += "(\(trouble))\n" }
            }
        }
        return s
    }

    /// The command draws on a screen or never ends by itself: a session is suggested.
    /// (The same list as `wants_terminal` in src/gather.rs.)
    nonisolated static func wantsTerminal(_ command: String) -> Bool {
        let screen: Set<String> = ["top", "htop", "btop", "atop", "iotop", "nano", "vi", "vim", "nvim", "emacs", "less", "more", "man", "watch", "tmux", "screen", "mc"]
        let follow: Set<String> = ["tail", "journalctl", "docker", "dmesg", "kubectl", "podman"]
        return command.split(whereSeparator: { "|;&\n".contains($0) }).contains { part in
            let words = part.split(whereSeparator: \.isWhitespace).drop { $0 == "sudo" || $0.contains("=") }
            guard let first = words.first else { return false }
            let name = String(first.split(separator: "/").last ?? first)
            return screen.contains(name) || (follow.contains(name) && words.dropFirst().contains { ["-f", "-F", "--follow"].contains(String($0)) })
        }
    }
}

/// The answers.
struct GatherList: View {
    @EnvironmentObject var app: AppState
    @ObservedObject var model: GatherModel
    let close: () -> Void
    @State private var open: Set<UInt64> = []
    @State private var troubledOnly = false

    var body: some View {
        HausListe {
            HausKopf { summary }
            Section {
                Text(model.command).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(4)
                if model.troubled > 0 {
                    Toggle(tr("Nur mit Fehler", "Errors only"), isOn: $troubledOnly)
                }
            } footer: {
                if !model.done {
                    HausFuss(tr("Bitte die App offen lassen, bis alle fertig sind: im Hintergrund trennt iOS die Verbindungen.", "Please keep the app open until all have finished: in the background iOS closes the connections."))
                }
            }
            Section {
                ForEach(model.hosts.filter { !troubledOnly || !model.state($0).isFine }) { h in
                    let s = model.state(h)
                    DisclosureGroup(isExpanded: Binding(get: { open.contains(h.id) }, set: { if $0 { open.insert(h.id) } else { open.remove(h.id) } })) {
                        answer(h, s)
                    } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Group {
                                if s.isDone { HausForm(s.zustand) } else { ProgressView().controlSize(.small) }
                            }
                            .frame(width: 20)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(h.displayName).fontWeight(.medium).foregroundStyle(Haus.text)
                                Text(s.line).font(.footnote.monospaced()).foregroundStyle(s.zustand == .rot ? Haus.rotText : Haus.leise).lineLimit(1)
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle(tr("Ergebnisse", "Results"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                if model.done {
                    Button(tr("Schließen", "Close")) { close() }
                } else {
                    Button(tr("Abbrechen", "Cancel")) { model.stop() }
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button(tr("Alles kopieren", "Copy all"), systemImage: "doc.on.doc") { UIPasteboard.general.string = model.text }
                    Button(tr("Alle aufklappen", "Expand all"), systemImage: "chevron.down") { open = Set(model.hosts.map(\.id)) }
                    Button(tr("Erneut ausführen", "Run again"), systemImage: "arrow.clockwise") { model.start(app) }.disabled(!model.done)
                } label: {
                    Label(tr("Mehr", "More"), systemImage: "ellipsis.circle")
                }
            }
        }
        .interactiveDismissDisabled(!model.done)
        .onAppear {
            if ProcessInfo.processInfo.arguments.contains("--vorschau-beispiele"), let h = model.hosts.first { open = [h.id] }
        }
        .onDisappear { model.stop() }
    }

    private var summary: some View {
        let (good, bad, all) = (model.fine, model.troubled, model.hosts.count)
        return HStack(spacing: 18) {
            HausSegmentRing(zustaende: model.hosts.map { model.state($0).zustand }, zahl: "\(good)", wort: tr("von \(all)", "of \(all)"))
            VStack(alignment: .leading, spacing: 4) {
                Text(!model.done ? tr("\(good + bad) von \(all) Hosts fertig", "\(good + bad) of \(all) hosts finished")
                     : bad == 1 ? tr("Auf 1 Host gab es ein Problem", "There was a problem on 1 host")
                     : bad > 1 ? tr("Auf \(bad) Hosts gab es ein Problem", "There was a problem on \(bad) hosts")
                     : all == 1 ? tr("Ausgeführt", "Done") : tr("Auf allen \(all) Hosts ausgeführt", "Done on all \(all) hosts"))
                    .font(.title3.weight(.semibold))
                Text(bad > 0 ? tr("\(good) ohne Fehler · \(bad) mit Fehler", "\(good) without errors · \(bad) with errors") : tr("\(good) ohne Fehler", "\(good) without errors"))
                    .font(.subheadline).foregroundStyle(Haus.leise)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .hausKarte(model.done && bad > 0 ? .rot : nil)
    }

    @ViewBuilder
    private func answer(_ h: Host, _ s: GatherState) -> some View {
        if case .done(let out, let cut, let trouble, _) = s {
            if let trouble { Text(trouble).font(.footnote).foregroundStyle(Haus.rotText) }
            if !out.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    Text(out).font(.caption.monospaced()).foregroundStyle(Haus.text).textSelection(.enabled).fixedSize(horizontal: true, vertical: true)
                }
                if cut { Text(tr("Die Ausgabe war länger; gezeigt wird der Anfang.", "The output was longer; its beginning is shown.")).font(.footnote).foregroundStyle(Haus.leise) }
                Button(tr("Kopieren", "Copy"), systemImage: "doc.on.doc") { UIPasteboard.general.string = out }
                    .font(.footnote.weight(.medium)).foregroundStyle(Haus.mint).buttonStyle(.borderless).frame(minHeight: 32)
            } else if trouble == nil {
                Text(tr("Der Befehl hat nichts ausgegeben.", "The command printed nothing.")).font(.footnote).foregroundStyle(Haus.leise)
            }
        } else {
            Text(s.line).font(.footnote).foregroundStyle(Haus.leise)
        }
    }
}
