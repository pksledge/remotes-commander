import SwiftUI
import UIKit

struct SnippetsView: View {
    @EnvironmentObject var app: AppState
    @State private var search = ""
    @State private var category: String? = nil
    @State private var editing: Snippet?
    @State private var pending: PendingSnippet?
    @State private var runOn: RunRequest?
    /// The categories that show everything.
    @State private var open: Set<String> = []
    /// The own snippet about to be deleted, waiting for the "yes".
    @State private var deleting: Snippet?

    private static let few = 5

    private var categories: [String] {
        var out: [String] = []
        for s in app.vault.snippets {
            let g = s.group.trimmingCharacters(in: .whitespaces)
            if !g.isEmpty && !out.contains(g) { out.append(g) }
        }
        for c in Library.categories where !out.contains(c) { out.append(c) }
        return out
    }

    private struct Row: Identifiable {
        var id: String
        var category: String
        var name: String
        var command: String
        var own: Snippet?
    }

    private var rows: [Row] {
        let q = search.lowercased()
        var out = app.vault.snippets.map {
            Row(id: "own-\($0.id)", category: $0.group.trimmingCharacters(in: .whitespaces), name: $0.name, command: $0.command, own: $0)
        }
        out += Library.entries.enumerated().map {
            Row(id: "lib-\($0.offset)", category: $0.element.category, name: tr($0.element.name), command: $0.element.command, own: nil)
        }
        return out.filter { r in
            let inCategory: Bool
            switch category {
            case nil: inCategory = true
            case .some(""): inCategory = r.own != nil
            case .some(let c): inCategory = r.category == c
            }
            return inCategory && (q.isEmpty || r.name.lowercased().contains(q) || r.command.lowercased().contains(q) || r.category.lowercased().contains(q) || tr(r.category).lowercased().contains(q))
        }
    }

    var body: some View {
        NavigationStack {
            HausListe {
                HausKopf {
                    HausAuswahl {
                        chip(tr("Alle", "All"), nil)
                        chip(tr("Meine Snippets", "My snippets"), "")
                        ForEach(categories, id: \.self) { chip(tr($0), $0) }
                    }
                }
                let all = rows
                if all.isEmpty {
                    Text(category == "" && search.isEmpty ? tr("Noch keine eigenen Snippets. Mit dem Plus oben legen Sie eines an.", "No snippets of your own yet. Add one with the plus at the top.") : tr("Keine Treffer", "No results"))
                        .foregroundStyle(Haus.leise)
                }
                ForEach([""] + categories, id: \.self) { cat in
                    let inCat = all.filter { $0.category == cat }
                    if !inCat.isEmpty {
                        // The library is long: the first few of each kind, the rest behind a tap.
                        let short = category == nil && search.isEmpty && inCat.count > Self.few + 1 && !open.contains(cat)
                        Section {
                            ForEach(short ? Array(inCat.prefix(Self.few)) : inCat) { r in row(r) }
                            if short {
                                Button(tr("Weitere \(inCat.count - Self.few) zeigen", "Show \(inCat.count - Self.few) more")) { withAnimation { _ = open.insert(cat) } }
                                    .font(.subheadline.weight(.medium)).foregroundStyle(Haus.mint).frame(minHeight: 32)
                            }
                        } header: {
                            Text(cat.isEmpty ? tr("Meine Snippets", "My snippets") : tr(cat)).textCase(nil)
                        }
                    }
                }
            }
            .searchable(text: $search, prompt: tr("Befehle suchen, z. B. docker, log", "Search commands, e.g. docker, log"))
            .navigationTitle("Snippets")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { editing = Snippet() } label: { Label(tr("Neues Snippet", "New snippet"), systemImage: "plus") }
                }
            }
            .sheet(item: $editing) { s in SnippetEditor(snippet: s) }
            .sheet(item: $pending) { p in PlaceholderSheet(pending: p) }
            .sheet(item: $runOn) { r in RunTargetsSheet(request: r) }
            #if DEBUG
            .task {
                // "--sammelbefehl [liste]": the choice of hosts for a command, or its answers.
                let args = ProcessInfo.processInfo.arguments
                guard let i = args.firstIndex(of: "--sammelbefehl") else { return }
                try? await Task.sleep(for: .milliseconds(800))
                runOn = RunRequest(name: tr("Speicherplatz", "Disk space"), command: "df -h /; uptime -p", preview: args.indices.contains(i + 1) && args[i + 1] == "liste" ? 2 : 1)
            }
            #endif
            .alert(
                tr("Snippet „\(deleting?.name ?? "")“ löschen?", "Delete snippet “\(deleting?.name ?? "")”?"),
                isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })
            ) {
                Button(tr("Löschen", "Delete"), role: .destructive) {
                    if let s = deleting { app.deleteSnippet(s.id) }
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
            }
        }
    }

    private func chip(_ label: String, _ value: String?) -> some View {
        HausWahl(titel: label, an: category == value) { category = value }
    }

    @ViewBuilder
    private func row(_ r: Row) -> some View {
        Button { runOn = RunRequest(name: r.name, command: r.command) } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(r.name).font(.body.weight(.medium)).foregroundStyle(Haus.text)
                    Text(r.command).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(3)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "play").font(.footnote).foregroundStyle(Haus.sehrLeise).accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.vertical, 2)
        .accessibilityHint(tr("Wählt aus, wo der Befehl läuft", "Chooses where the command runs"))
        .contextMenu {
            Button(tr("Ausführen auf …", "Run on …"), systemImage: "play.rectangle.on.rectangle") {
                runOn = RunRequest(name: r.name, command: r.command)
            }
            if !app.sessions.isEmpty {
                Menu(tr("In Sitzung ausführen", "Run in session")) {
                    ForEach(app.sessions) { s in
                        Button(s.title) {
                            if Placeholders.names(in: r.command).isEmpty {
                                s.send(text: r.command + "\r")
                            } else {
                                pending = PendingSnippet(command: r.command) { s.send(text: $0 + "\r") }
                            }
                        }
                    }
                }
            }
            Button(tr("Kopieren", "Copy"), systemImage: "doc.on.doc") { UIPasteboard.general.string = r.command }
            if let own = r.own {
                Button(tr("Bearbeiten", "Edit"), systemImage: "pencil") { editing = own }
                Button(tr("Löschen", "Delete"), systemImage: "trash", role: .destructive) { deleting = own }
            } else {
                Button(tr("Anpassen", "Customize"), systemImage: "square.and.pencil") {
                    editing = Snippet(id: 0, name: r.name, command: r.command, group: r.category)
                }
            }
        }
        .swipeActions(allowsFullSwipe: false) {
            if let own = r.own {
                Button(tr("Löschen", "Delete")) { deleting = own }.tint(Theme.danger)
            }
            Button(tr("Kopieren", "Copy")) { UIPasteboard.general.string = r.command }.tint(Haus.grau)
        }
        .swipeActions(edge: .leading) {
            Button(tr("Ausführen …", "Run …")) { runOn = RunRequest(name: r.name, command: r.command) }.tint(Haus.mintLinie)
        }
    }
}

struct RunRequest: Identifiable {
    let id = UUID()
    let name: String
    let command: String
    /// For the pictures: 1 ticks some hosts, 2 runs it with made-up answers.
    var preview = 0
}

/// Where a snippet runs: any number of open sessions and SSH hosts at once.
/// A host without a session gets one; the command runs once its shell
/// is there.
struct RunTargetsSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    let request: RunRequest
    @State private var sessions: Set<UUID> = []
    @State private var hosts: Set<UInt64> = []
    @State private var placeholders: PendingSnippet?
    @State private var filter = ""
    /// The answers in one list (true) or a session per host; nil: the list as soon as there
    /// is more than one host and the command needs no terminal.
    @State private var inList: Bool?
    @State private var gather: GatherModel?

    private var listed: Bool { !hosts.isEmpty && (inList ?? (hosts.count > 1 && !GatherModel.wantsTerminal(request.command))) }

    private var sshHosts: [Host] {
        let q = filter.lowercased()
        return app.vault.hosts.filter { $0.ssh && (q.isEmpty || $0.matches(q)) }
            .sorted { $0.displayName.localizedCaseInsensitiveCompare($1.displayName) == .orderedAscending }
    }

    var body: some View {
        NavigationStack {
            if let gather {
                GatherList(model: gather) { dismiss() }
            } else {
                choice
            }
        }
    }

    private var choice: some View {
            HausListe {
                Section {
                    Text(request.command).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(4)
                }
                if !app.sessions.isEmpty {
                    Section(tr("Offene Sitzungen", "Open sessions")) {
                        ForEach(app.sessions) { s in
                            toggleRow(s.title, subtitle: s.host.subtitle, on: sessions.contains(s.id)) {
                                if sessions.contains(s.id) { sessions.remove(s.id) } else { sessions.insert(s.id) }
                            }
                        }
                    }
                }
                Section {
                    Toggle(tr("Ergebnisse in einer Liste", "Results in one list"), isOn: Binding(get: { listed }, set: { inList = $0 })).disabled(hosts.isEmpty)
                } footer: {
                    HausFuss(listed ? tr("Läuft im Hintergrund auf allen gewählten Hosts; die Ausgaben stehen untereinander.", "Runs in the background on all chosen hosts; the output is shown one below the other.")
                             : tr("Jeder Host bekommt eine Sitzung, die offen bleibt. Nötig für Befehle, die etwas fragen oder weiterlaufen.", "Each host gets a session that stays open. Needed for commands that ask something or keep running."))
                }
                Section("Hosts") {
                    ForEach(sshHosts) { h in
                        toggleRow(h.displayName, subtitle: h.subtitle, on: hosts.contains(h.id)) {
                            if hosts.contains(h.id) { hosts.remove(h.id) } else { hosts.insert(h.id) }
                        }
                    }
                }
            }
            .searchable(text: $filter, prompt: tr("Hosts suchen", "Search hosts"))
            .navigationTitle(request.name.isEmpty ? tr("Ausführen", "Run") : request.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Ausführen (\(sessions.count + hosts.count))", "Run (\(sessions.count + hosts.count))")) { start() }
                        .disabled(sessions.isEmpty && hosts.isEmpty)
                }
            }
            .onAppear {
                if request.preview > 0 {
                    hosts = Set(sshHosts.filter { $0.kind != "windows" }.prefix(5).map(\.id))
                    if request.preview == 2 { start() }
                    return
                }
                // The hosts ticked last time for this command.
                if let last = app.vault.snippetTargets[request.command] {
                    hosts = Set(last.filter { id in app.vault.hosts.contains { $0.id == id && $0.ssh } })
                }
            }
            .sheet(item: $placeholders) { p in PlaceholderSheet(pending: p) }
    }

    private func toggleRow(_ title: String, subtitle: String, on: Bool, toggle: @escaping () -> Void) -> some View {
        Button(action: toggle) {
            HStack {
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(on ? Haus.mint : Haus.sehrLeise)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).foregroundStyle(Haus.text)
                    if !subtitle.isEmpty {
                        Text(subtitle).font(.footnote).foregroundStyle(Haus.leise)
                    }
                }
            }
            .frame(minHeight: 40)
        }
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func start() {
        let chosenSessions = app.sessions.filter { sessions.contains($0.id) }
        let chosenHosts = app.vault.hosts.filter { hosts.contains($0.id) }
        app.vault.snippetTargets[request.command] = Array(hosts)
        app.save()
        let inOne = listed
        let runAll: @MainActor (String) -> Void = { command in
            for s in chosenSessions { s.run(command) }
            if inOne {
                let model = GatherModel(command: command, hosts: chosenHosts)
                model.start(app)
                gather = model
                return
            }
            for h in chosenHosts { app.openSession(for: h).run(command) }
            dismiss()
        }
        if Placeholders.names(in: request.command).isEmpty {
            runAll(request.command)
        } else {
            placeholders = PendingSnippet(command: request.command, run: runAll)
        }
    }
}

extension Snippet {
    /// For sheets: a new snippet has id 0 until it's saved.
    var sheetId: String { "\(id)-\(name)-\(command)" }
}

struct SnippetEditor: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @State var snippet: Snippet

    var body: some View {
        NavigationStack {
            HausFormular {
                TextField("Name", text: $snippet.name, prompt: Text(verbatim: "")).beschriftet("Name")
                TextField(tr("Kategorie", "Category"), text: $snippet.group, prompt: Text(tr("leer = Meine Snippets", "empty = My snippets"))).beschriftet(tr("Kategorie", "Category"))
                Section(tr("Befehl", "Command")) {
                    TextEditor(text: $snippet.command)
                        .font(.system(.body, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 120)
                }
            }
            .navigationTitle(snippet.id == 0 ? tr("Neues Snippet", "New snippet") : tr("Snippet bearbeiten", "Edit snippet"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Speichern", "Save")) {
                        app.upsert(snippet)
                        dismiss()
                    }
                    .disabled(snippet.command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}
