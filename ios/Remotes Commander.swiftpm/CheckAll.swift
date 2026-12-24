import SwiftUI

// "Alle prüfen": the connection check for all hosts of the list at once – one row per
// host with what its check came to, the lines behind a tap. Checked from this device,
// in the network it is in. Where SSH answers, the maintenance look follows
// (Upkeep.swift): it signs in and only reads; nothing is changed.

/// Runs the checks, a few hosts at a time, and keeps what they found.
@MainActor
final class CheckAllModel: ObservableObject {
    @Published private(set) var lines: [UInt64: [CheckLine]] = [:]
    @Published private(set) var done: Set<UInt64> = []
    /// What the maintenance looks found.
    @Published private(set) var upkeep: [UInt64: Upkeep] = [:]
    @Published private(set) var running = false
    /// Counts the runs, so a line of an earlier one belongs to none.
    private var round = 0

    /// How many hosts are checked at the same time.
    static let atOnce = 6

    func run(_ hosts: [Host], app: AppState) async {
        round += 1
        let mine = round
        lines = [:]
        done = []
        upkeep = [:]
        if ProcessInfo.processInfo.arguments.contains("--vorschau-beispiele") {
            for (n, h) in hosts.enumerated() { pretend(h, n) }
            return
        }
        let (sshConfig, knownHosts) = (app.sshConfig, app.knownHosts)
        running = true
        await withTaskGroup(of: Void.self) { group in
            var rest = hosts.makeIterator()
            for _ in 0..<Self.atOnce {
                guard let h = rest.next() else { break }
                group.addTask { await self.check(h, mine, sshConfig, knownHosts, app) }
            }
            for await _ in group {
                if let h = rest.next() {
                    group.addTask { await self.check(h, mine, sshConfig, knownHosts, app) }
                }
            }
        }
        if round == mine { running = false }
    }

    private nonisolated func check(_ h: Host, _ mine: Int, _ sshConfig: String, _ knownHosts: String, _ app: AppState) async {
        await ConnectionCheck.run(h, sshConfig: sshConfig, knownHosts: knownHosts) { line in
            guard self.round == mine else { return }
            self.lines[h.id, default: []].append(line)
        }
        if h.ssh, await ConnectionCheck.sshAnswered(lines[h.id] ?? []) {
            let (u, line) = await ConnectionCheck.upkeep(h, app: app)
            await MainActor.run {
                guard self.round == mine else { return }
                self.lines[h.id, default: []].append(line)
                self.upkeep[h.id] = u
            }
        }
        await MainActor.run {
            guard self.round == mine else { return }
            self.done.insert(h.id)
        }
    }

    func verdict(_ h: Host) -> CheckVerdict? {
        done.contains(h.id) ? CheckVerdict.of(lines[h.id] ?? []).with(upkeep[h.id]) : nil
    }

    /// The preview's answers: made up, a few with something to look at.
    private func pretend(_ h: Host, _ index: Int) {
        let a = h.address
        var v: [CheckLine] = []
        let down = index % 5 == 3
        for p in ConnectionCheck.probes(h) {
            v.append(down ? CheckLine(mark: .fail, what: tr("Adresse", "Address") + " · \(p.name)", detail: tr("\(a) antwortet nicht", "\(a) does not answer"))
                     : CheckLine(mark: .ok, what: tr("Adresse", "Address") + " · \(p.name)", detail: tr("\(a) antwortet (\(2 + index % 7) ms)", "\(a) responds (\(2 + index % 7) ms)")))
        }
        if h.ssh && !down {
            v.append(CheckLine(mark: .ok, what: tr("SSH-Anmeldung", "SSH login"), detail: tr("klappt", "works")))
            upkeep[h.id] = .example(index, windows: h.kind == "windows")
        }
        for page in h.web { v.append(CheckLine(mark: .ok, what: "Web · \(page.displayName)", detail: tr("antwortet", "responds"))) }
        lines[h.id] = v
        done.insert(h.id)
    }

    func counts(_ hosts: [Host]) -> CheckCounts {
        var c = CheckCounts()
        for h in hosts {
            if let v = verdict(h) { c.add(v.mark) } else { c.running += 1 }
        }
        return c
    }
}

struct CheckAllSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    /// The hosts the list showed when "Alle prüfen" was chosen.
    let hosts: [Host]
    @StateObject private var model = CheckAllModel()
    @State private var problemsOnly = false
    @State private var open: Set<UInt64> = []
    @State private var round = 0

    /// While it runs the rows stay where they are; then what needs a look comes first.
    private var rows: [Host] {
        var out = hosts
        if !model.running {
            func rank(_ h: Host) -> Int {
                switch model.verdict(h)?.mark {
                case .fail: return 0
                case .warn: return 1
                case .ok: return 2
                default: return 3
                }
            }
            out = hosts.enumerated().sorted { a, b in
                let (ra, rb) = (rank(a.element), rank(b.element))
                return ra != rb ? ra < rb : a.offset < b.offset
            }.map(\.element)
        }
        if problemsOnly {
            out = out.filter { h in
                guard let v = model.verdict(h) else { return true }
                return v.mark == .warn || v.mark == .fail
            }
        }
        return out
    }

    var body: some View {
        NavigationStack {
            HausListe {
                HausKopf { summary }
                Section {
                    Toggle(tr("Nur Auffälliges", "Problems only"), isOn: $problemsOnly)
                } footer: {
                    HausFuss(tr("Geprüft wird von diesem Gerät aus, mit dem Netz, in dem es gerade ist. Über SSH wird nur nachgesehen: Speicher, Updates und Neustart. Verändert wird nichts.", "The check runs from this device, on the network it is currently on. Over SSH it only looks: storage, updates and restart. Nothing is changed."))
                }
                Section {
                    ForEach(rows) { h in
                        DisclosureGroup(isExpanded: Binding(
                            get: { open.contains(h.id) },
                            set: { if $0 { open.insert(h.id) } else { open.remove(h.id) } }
                        )) {
                            ForEach((model.lines[h.id] ?? []) + (model.upkeep[h.id]?.lines ?? [])) { l in
                                CheckLineRow(line: l)
                            }
                        } label: {
                            CheckAllRow(host: h, verdict: model.verdict(h), upkeep: model.upkeep[h.id], started: !(model.lines[h.id] ?? []).isEmpty)
                        }
                    }
                    if rows.isEmpty {
                        Text(tr("Nichts Auffälliges: alle geprüften Hosts sind in Ordnung.", "Nothing unusual: all checked hosts are fine.")).foregroundStyle(Haus.leise)
                    }
                }
            }
            .navigationTitle(tr("Alle prüfen", "Check all"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Schließen", "Close")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Noch einmal", "Again")) { round += 1 }.disabled(model.running)
                }
            }
            .task(id: round) {
                await model.run(hosts, app: app)
            }
        }
    }
}

extension CheckAllSheet {
    /// The ring with one segment per host, and what it means in a sentence.
    fileprivate var summary: some View {
        let c = model.counts(hosts)
        let done = hosts.count - c.running
        let bad = c.fail + c.warn
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 18) { ring(c); words(c, done, bad).frame(minWidth: 180, alignment: .leading) }
            VStack(alignment: .leading, spacing: 14) { ring(c); words(c, done, bad) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .hausKarte(model.running || bad == 0 ? nil : c.fail > 0 ? .rot : .gelb)
    }

    private func ring(_ c: CheckCounts) -> some View {
        HausSegmentRing(zustaende: hosts.map { model.verdict($0)?.mark.zustand ?? .grau }, zahl: "\(c.ok)", wort: tr("von \(hosts.count) gut", "of \(hosts.count) good"))
    }

    private func words(_ c: CheckCounts, _ done: Int, _ bad: Int) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(model.running ? tr("Prüft … \(done) von \(hosts.count)", "Checking … \(done) of \(hosts.count)")
                 : c.fail > 0 ? (c.fail == 1 ? tr("Ein Host antwortet nicht richtig", "One host does not answer properly") : tr("\(c.fail) Hosts antworten nicht richtig", "\(c.fail) hosts do not answer properly"))
                 : c.warn > 0 ? tr("Erreichbar, mit Hinweisen", "Reachable, with notes")
                 : c.ok > 0 ? tr("Alles erreichbar", "Everything is reachable") : tr("Nichts zu prüfen", "Nothing to check"))
                .font(.title3.weight(.semibold))
            Text(c.text).font(.subheadline).foregroundStyle(Haus.leise)
            let upkeep = Upkeep.sum(hosts.compactMap { model.upkeep[$0.id] })
            if !upkeep.isEmpty { Text(upkeep).font(.subheadline).foregroundStyle(Haus.leise) }
        }
    }
}

extension CheckLine.Mark {
    var zustand: HausZustand {
        switch self {
        case .ok: return .gruen
        case .warn: return .gelb
        case .fail: return .rot
        case .info: return .grau
        }
    }
}

/// One host of "Alle prüfen": a mark, its name, and what the check came to.
private struct CheckAllRow: View {
    let host: Host
    /// nil while the host is waiting or being checked.
    let verdict: CheckVerdict?
    let upkeep: Upkeep?
    let started: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Group {
                if let v = verdict {
                    HausForm(v.mark.zustand)
                } else {
                    Image(systemName: "circle.dotted").foregroundStyle(Theme.dim)
                }
            }
            .frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(host.displayName).fontWeight(.medium).foregroundStyle(Haus.text)
                Text(verdict?.text ?? (started ? tr("prüft …", "checking …") : tr("wartet …", "waiting …")))
                    .font(.footnote)
                    .foregroundStyle(verdict?.mark == .fail ? Haus.rotText : Haus.leise)
                    .lineLimit(2)
                if verdict != nil, let upkeep, !upkeep.short.isEmpty {
                    Text(upkeep.short)
                        .font(.footnote)
                        .foregroundStyle(upkeep.wantsAttention ? Haus.gelb : Haus.leise)
                }
            }
        }
    }
}

/// One line of a connection check: a mark, what was checked, what came out.
struct CheckLineRow: View {
    let line: CheckLine

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            HausForm(line.mark.zustand).frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(line.what).font(.subheadline.weight(.medium)).foregroundStyle(Haus.text)
                Text(line.detail).font(.footnote).foregroundStyle(Haus.leise)
            }
        }
    }
}

/// What "Alle prüfen" was opened for.
struct CheckAllTarget: Identifiable {
    let id = UUID()
    let hosts: [Host]
}
