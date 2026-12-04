import SwiftUI

// "Alle prüfen": the connection check for all hosts of the list at once – one row per
// host with what its check came to, the lines behind a tap. Checked from this device,
// in the network it is in; nothing signs in anywhere and nothing is changed.

/// Runs the checks, a few hosts at a time, and keeps what they found.
@MainActor
final class CheckAllModel: ObservableObject {
    @Published private(set) var lines: [UInt64: [CheckLine]] = [:]
    @Published private(set) var done: Set<UInt64> = []
    @Published private(set) var running = false
    /// Counts the runs, so a line of an earlier one belongs to none.
    private var round = 0

    /// How many hosts are checked at the same time.
    static let atOnce = 6

    func run(_ hosts: [Host], sshConfig: String, knownHosts: String) async {
        round += 1
        let mine = round
        lines = [:]
        done = []
        running = true
        await withTaskGroup(of: Void.self) { group in
            var rest = hosts.makeIterator()
            for _ in 0..<Self.atOnce {
                guard let h = rest.next() else { break }
                group.addTask { await self.check(h, mine, sshConfig, knownHosts) }
            }
            for await _ in group {
                if let h = rest.next() {
                    group.addTask { await self.check(h, mine, sshConfig, knownHosts) }
                }
            }
        }
        if round == mine { running = false }
    }

    private nonisolated func check(_ h: Host, _ mine: Int, _ sshConfig: String, _ knownHosts: String) async {
        await ConnectionCheck.run(h, sshConfig: sshConfig, knownHosts: knownHosts) { line in
            guard self.round == mine else { return }
            self.lines[h.id, default: []].append(line)
        }
        await MainActor.run {
            guard self.round == mine else { return }
            self.done.insert(h.id)
        }
    }

    func verdict(_ h: Host) -> CheckVerdict? {
        done.contains(h.id) ? CheckVerdict.of(lines[h.id] ?? []) : nil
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
            List {
                Section {
                    HStack(spacing: 10) {
                        if model.running { ProgressView().controlSize(.small) }
                        Text(model.counts(hosts).text).font(.subheadline)
                    }
                    Toggle("Nur Auffälliges", isOn: $problemsOnly)
                } footer: {
                    Text("Geprüft wird von diesem Gerät aus, mit dem Netz, in dem es gerade ist. Angemeldet wird dabei nirgends, und es wird nichts verändert.")
                }
                Section {
                    ForEach(rows) { h in
                        DisclosureGroup(isExpanded: Binding(
                            get: { open.contains(h.id) },
                            set: { if $0 { open.insert(h.id) } else { open.remove(h.id) } }
                        )) {
                            ForEach(model.lines[h.id] ?? []) { l in
                                CheckLineRow(line: l)
                            }
                        } label: {
                            CheckAllRow(host: h, verdict: model.verdict(h), started: !(model.lines[h.id] ?? []).isEmpty)
                        }
                    }
                    if rows.isEmpty {
                        Text("Nichts Auffälliges: alle geprüften Hosts sind in Ordnung.").foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("Alle prüfen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Schließen") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Noch einmal") { round += 1 }.disabled(model.running)
                }
            }
            .task(id: round) {
                await model.run(hosts, sshConfig: app.sshConfig, knownHosts: app.knownHosts)
            }
        }
    }
}

/// One host of "Alle prüfen": a mark, its name, and what the check came to.
private struct CheckAllRow: View {
    let host: Host
    /// nil while the host is waiting or being checked.
    let verdict: CheckVerdict?
    let started: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Group {
                if let v = verdict {
                    Image(systemName: CheckLineRow.symbol(v.mark)).foregroundStyle(CheckLineRow.color(v.mark))
                } else {
                    Image(systemName: "circle.dotted").foregroundStyle(Theme.dim)
                }
            }
            .frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(host.displayName).font(.subheadline.weight(.semibold))
                Text(verdict?.text ?? (started ? "prüft …" : "wartet …"))
                    .font(.footnote)
                    .foregroundStyle(verdict?.mark == .fail ? Theme.danger : Color.secondary)
                    .lineLimit(2)
            }
        }
    }
}

/// One line of a connection check: a mark, what was checked, what came out.
struct CheckLineRow: View {
    let line: CheckLine

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: Self.symbol(line.mark)).foregroundStyle(Self.color(line.mark)).frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(line.what).font(.subheadline.weight(.semibold))
                Text(line.detail).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    static func symbol(_ m: CheckLine.Mark) -> String {
        switch m {
        case .ok: return "checkmark.circle.fill"
        case .warn: return "exclamationmark.triangle.fill"
        case .fail: return "xmark.circle.fill"
        case .info: return "info.circle"
        }
    }

    static func color(_ m: CheckLine.Mark) -> Color {
        switch m {
        case .ok: return Theme.accent
        case .warn: return Theme.warn
        case .fail: return Theme.danger
        case .info: return Theme.dim
        }
    }
}

/// What "Alle prüfen" was opened for.
struct CheckAllTarget: Identifiable {
    let id = UUID()
    let hosts: [Host]
}
