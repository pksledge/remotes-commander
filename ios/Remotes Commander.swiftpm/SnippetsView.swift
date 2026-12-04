import SwiftUI
import UIKit

struct SnippetsView: View {
    @EnvironmentObject var app: AppState
    @State private var search = ""
    @State private var category: String? = nil
    @State private var editing: Snippet?
    @State private var pending: PendingSnippet?
    @State private var runOn: RunRequest?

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
            Row(id: "lib-\($0.offset)", category: $0.element.category, name: $0.element.name, command: $0.element.command, own: nil)
        }
        return out.filter { r in
            let inCategory: Bool
            switch category {
            case nil: inCategory = true
            case .some(""): inCategory = r.own != nil
            case .some(let c): inCategory = r.category == c
            }
            return inCategory && (q.isEmpty || r.name.lowercased().contains(q) || r.command.lowercased().contains(q) || r.category.lowercased().contains(q))
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            chip("Alle", nil)
                            chip("Meine Snippets", "")
                            ForEach(categories, id: \.self) { chip($0, $0) }
                        }
                        .padding(.vertical, 2)
                    }
                }
                let all = rows
                ForEach([""] + categories, id: \.self) { cat in
                    let inCat = all.filter { $0.category == cat }
                    if !inCat.isEmpty {
                        Section(cat.isEmpty ? "Meine Snippets" : cat) {
                            ForEach(inCat) { r in row(r) }
                        }
                    }
                }
            }
            .searchable(text: $search, prompt: "Befehle suchen, z. B. docker, log")
            .navigationTitle("Snippets")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { editing = Snippet() } label: { Label("Neues Snippet", systemImage: "plus") }
                }
            }
            .sheet(item: $editing) { s in SnippetEditor(snippet: s) }
            .sheet(item: $pending) { p in PlaceholderSheet(pending: p) }
            .sheet(item: $runOn) { r in RunTargetsSheet(request: r) }
        }
    }

    private func chip(_ label: String, _ value: String?) -> some View {
        Button(label) { category = value }
            .buttonStyle(.bordered)
            .tint(category == value ? Theme.accent : .gray)
            .font(.subheadline)
    }

    @ViewBuilder
    private func row(_ r: Row) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(r.name).font(.body.weight(.medium))
            Text(r.command).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(3)
        }
        .contentShape(Rectangle())
        .onTapGesture { runOn = RunRequest(name: r.name, command: r.command) }
        .contextMenu {
            Button("Ausführen auf …", systemImage: "play.rectangle.on.rectangle") {
                runOn = RunRequest(name: r.name, command: r.command)
            }
            if !app.sessions.isEmpty {
                Menu("In Sitzung ausführen") {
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
            Button("Kopieren", systemImage: "doc.on.doc") { UIPasteboard.general.string = r.command }
            if let own = r.own {
                Button("Bearbeiten", systemImage: "pencil") { editing = own }
                Button("Löschen", systemImage: "trash", role: .destructive) { app.deleteSnippet(own.id) }
            } else {
                Button("Anpassen", systemImage: "square.and.pencil") {
                    editing = Snippet(id: 0, name: r.name, command: r.command, group: r.category)
                }
            }
        }
        .swipeActions {
            if let own = r.own {
                Button("Löschen", role: .destructive) { app.deleteSnippet(own.id) }
            }
            Button("Kopieren") { UIPasteboard.general.string = r.command }.tint(.blue)
        }
        .swipeActions(edge: .leading) {
            Button("Ausführen") { runOn = RunRequest(name: r.name, command: r.command) }.tint(Theme.accent)
        }
    }
}

struct RunRequest: Identifiable {
    let id = UUID()
    let name: String
    let command: String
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

    private var sshHosts: [Host] {
        let q = filter.lowercased()
        return app.vault.hosts.filter { $0.ssh && (q.isEmpty || $0.matches(q)) }
            .sorted { $0.displayName.localizedCaseInsensitiveCompare($1.displayName) == .orderedAscending }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Text(request.command).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(4)
                }
                if !app.sessions.isEmpty {
                    Section("Offene Sitzungen") {
                        ForEach(app.sessions) { s in
                            toggleRow(s.title, subtitle: s.host.subtitle, on: sessions.contains(s.id)) {
                                if sessions.contains(s.id) { sessions.remove(s.id) } else { sessions.insert(s.id) }
                            }
                        }
                    }
                }
                Section("Hosts – neue Sitzung") {
                    ForEach(sshHosts) { h in
                        toggleRow(h.displayName, subtitle: h.subtitle, on: hosts.contains(h.id)) {
                            if hosts.contains(h.id) { hosts.remove(h.id) } else { hosts.insert(h.id) }
                        }
                    }
                }
            }
            .searchable(text: $filter, prompt: "Hosts suchen")
            .navigationTitle(request.name.isEmpty ? "Ausführen" : request.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Ausführen (\(sessions.count + hosts.count))") { start() }
                        .disabled(sessions.isEmpty && hosts.isEmpty)
                }
            }
            .onAppear {
                // The hosts ticked last time for this command.
                if let last = app.vault.snippetTargets[request.command] {
                    hosts = Set(last.filter { id in app.vault.hosts.contains { $0.id == id && $0.ssh } })
                }
            }
            .sheet(item: $placeholders) { p in PlaceholderSheet(pending: p) }
        }
    }

    private func toggleRow(_ title: String, subtitle: String, on: Bool, toggle: @escaping () -> Void) -> some View {
        Button(action: toggle) {
            HStack {
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(on ? Theme.accent : .secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).foregroundStyle(.primary)
                    if !subtitle.isEmpty {
                        Text(subtitle).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private func start() {
        let chosenSessions = app.sessions.filter { sessions.contains($0.id) }
        let chosenHosts = app.vault.hosts.filter { hosts.contains($0.id) }
        app.vault.snippetTargets[request.command] = Array(hosts)
        app.save()
        let runAll: @MainActor (String) -> Void = { command in
            for s in chosenSessions { s.run(command) }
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
            Form {
                TextField("Name", text: $snippet.name)
                TextField("Kategorie (leer = Meine Snippets)", text: $snippet.group)
                Section("Befehl") {
                    TextEditor(text: $snippet.command)
                        .font(.system(.body, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 120)
                }
            }
            .navigationTitle(snippet.id == 0 ? "Neues Snippet" : "Snippet bearbeiten")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Speichern") {
                        app.upsert(snippet)
                        dismiss()
                    }
                    .disabled(snippet.command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}
