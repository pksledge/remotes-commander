import SwiftUI
import UniformTypeIdentifiers

/// "Import / Export": backup, the shared storage point (sync server) and
/// bringing in snippets – the same page as in the Windows app.
struct ImportExportView: View {
    @EnvironmentObject var app: AppState
    @EnvironmentObject var sync: SyncEngine
    @State private var showCreate = false
    @State private var showPicker = false
    @State private var importItem: ImportItem?
    @State private var exportDoc: BackupDocument?
    @State private var showExporter = false
    @State private var showSnippets = false
    @State private var message: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Button { showCreate = true } label: { Label("Backup erstellen …", systemImage: "lock.doc") }
                    Button { showPicker = true } label: { Label("Backup einlesen …", systemImage: "square.and.arrow.down") }
                } header: {
                    Text("Alles auf einmal")
                } footer: {
                    Text("Hosts mit Gruppen, Snippets, Portweiterleitungen, Einstellungen, Verlauf, SSH-Schlüssel und SSH-Konfiguration in einer Datei mit Passwort – lesbar in Remotes! Commander für Windows, Mac, Linux, iPad und iPhone. Gespeichert wird dort, wo Sie es im Dialog wählen (z. B. „Auf meinem iPhone“, iCloud Drive oder ein Netzlaufwerk).")
                }

                SyncSection()

                Section {
                    Button { showSnippets = true } label: { Label("Snippets importieren …", systemImage: "text.badge.plus") }
                } header: {
                    Text("Einzelnes übernehmen")
                } footer: {
                    Text("Aus einer Datei oder eingefügtem Text (Liste, CSV, JSON).")
                }

                Section("Speicherorte") {
                    LabeledContent("Daten der App", value: "im App-Speicher dieses Geräts")
                    LabeledContent("SSH-Schlüssel", value: "im Schlüsselbund (nur dieses Gerät)")
                    LabeledContent("Hosts / Snippets", value: "\(app.vault.hosts.count) / \(app.vault.snippets.count)")
                    LabeledContent("Schlüssel", value: "\(app.keys.count)")
                }
            }
            .navigationTitle("Sicherung & Sync")
            .sheet(isPresented: $showCreate) {
                CreateBackupSheet { data in
                    exportDoc = BackupDocument(data: data)
                    showExporter = true
                }
            }
            .fileExporter(
                isPresented: $showExporter,
                document: exportDoc,
                contentType: .data,
                defaultFilename: "Remotes-Commander-Backup-\(Date.now.formatted(.iso8601.year().month().day())).\(Backup.fileExtension)"
            ) { result in
                if case .failure(let e) = result {
                    message = "Speichern fehlgeschlagen: \(e.localizedDescription)"
                } else if case .success(let url) = result {
                    message = "Backup gespeichert: \(url.lastPathComponent)"
                }
            }
            .fileImporter(isPresented: $showPicker, allowedContentTypes: [.item]) { result in
                switch result {
                case .success(let url):
                    let ok = url.startAccessingSecurityScopedResource()
                    defer { if ok { url.stopAccessingSecurityScopedResource() } }
                    if let d = try? Data(contentsOf: url) {
                        importItem = ImportItem(data: d)
                    } else {
                        message = "Die Datei konnte nicht gelesen werden."
                    }
                case .failure(let e):
                    message = e.localizedDescription
                }
            }
            .sheet(item: $importItem) { item in
                ReadBackupSheet(data: item.data) { summary in message = summary }
            }
            .sheet(isPresented: $showSnippets) {
                SnippetImportSheet { n in message = "\(n) Snippets übernommen." }
            }
            .alert("Remotes! Commander", isPresented: Binding(get: { message != nil }, set: { if !$0 { message = nil } })) {
                Button("OK") { message = nil }
            } message: {
                Text(message ?? "")
            }
        }
    }
}

/// The shared storage point: register with the Remotes! Commander sync server (Docker on the
/// Docker host, port 8797), see devices and status. Only the server – no cloud folder.
struct SyncSection: View {
    @EnvironmentObject var sync: SyncEngine
    @State private var server = ""
    @State private var token = ""
    @State private var password = ""
    @State private var password2 = ""
    @State private var deviceName = ""
    @State private var includeKeys = true
    @State private var probed: Bool?
    @State private var probeError: String?
    @State private var busy = false
    @State private var error: String?
    @State private var accessOpen = false
    @State private var accessError: String?

    var body: some View {
        Section {
            if sync.config.enabled {
                HStack {
                    if sync.running { ProgressView() } else {
                        Circle().fill(sync.isError ? Theme.warn : Theme.accent).frame(width: 9, height: 9)
                    }
                    Text(sync.running ? "Synchronisiere …" : (sync.status.isEmpty ? "Verbunden" : sync.status))
                        .font(.subheadline)
                }
                LabeledContent("Server", value: sync.config.server)
                if MiniHTTP.plainOutsideATunnel(sync.config.server) {
                    Text("Unverschlüsselter Weg (http) außerhalb von Tailscale: Der Zugangsschlüssel ist unterwegs lesbar. Besser die https-Adresse des Servers eintragen.")
                        .font(.footnote).foregroundStyle(Theme.warn)
                }
                DisclosureGroup("Adresse oder Zugangsschlüssel ändern", isExpanded: $accessOpen) {
                    TextField("Server-Adresse (https://…)", text: $server)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .keyboardType(.URL)
                    SecureField("Zugangsschlüssel (leer: bleibt)", text: $token)
                    if MiniHTTP.plainOutsideATunnel(server) {
                        Text("http ohne Tailscale: unverschlüsselt.").font(.footnote).foregroundStyle(Theme.warn)
                    }
                    Button("Prüfen und übernehmen", action: changeAccess)
                        .disabled(server.trimmingCharacters(in: .whitespaces).isEmpty || busy || sync.running)
                    if busy { ProgressView() }
                    if let accessError { Text(accessError).font(.footnote).foregroundStyle(Theme.warn) }
                    Text("Für den Umzug auf https oder einen erneuerten Schlüssel. Das Gerät bleibt registriert, es wird nichts neu angelegt.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                if sync.lastSync > 0 { LabeledContent("Zuletzt", value: ago(sync.lastSync)) }
                ForEach(sync.devices) { d in
                    HStack {
                        Image(systemName: d.platform == "ios" ? "iphone" : d.platform == "macos" ? "laptopcomputer" : "desktopcomputer")
                        Text(d.name)
                        if d.id == sync.config.deviceId { Text("dieses Gerät").font(.caption).foregroundStyle(Theme.accent) }
                        Spacer()
                        Text(ago(d.lastSeen)).font(.caption).foregroundStyle(.secondary)
                    }
                    .swipeActions {
                        if d.id != sync.config.deviceId {
                            Button("Entfernen", role: .destructive) { sync.removeDevice(d.id) }
                        }
                    }
                    .contextMenu {
                        if d.id != sync.config.deviceId {
                            Button("Aus der Liste entfernen", systemImage: "trash", role: .destructive) { sync.removeDevice(d.id) }
                        }
                    }
                }
                if !sync.conflicts.isEmpty {
                    DisclosureGroup("Unterschiedlich geändert (\(sync.conflicts.count))") {
                        Text("Diese Felder wurden auf zwei Geräten verschieden geändert, bevor sie sich abgleichen konnten. Es gilt der Stand vom gemeinsamen Speicherort; was hier stand, steht daneben – außer bei Kennwörtern, Notizen und Befehlen, die nur genannt werden.")
                            .font(.footnote).foregroundStyle(.secondary)
                        ForEach(sync.conflicts) { c in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(c.headline).font(.subheadline)
                                Text("\(c.detail) · \(ago(c.time))").font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Button("Liste leeren") { sync.clearConflicts() }
                    }
                }
                Toggle("SSH-Schlüssel mit teilen", isOn: Binding(get: { sync.config.includeKeys }, set: { sync.setIncludeKeys($0) }))
                Button("Jetzt synchronisieren") { sync.syncNow() }.disabled(sync.running)
                Button("Trennen", role: .destructive) { sync.disconnect() }
            } else {
                if sync.isError && !sync.status.isEmpty {
                    Text(sync.status).font(.footnote).foregroundStyle(Theme.warn)
                }
                TextField("Server-Adresse", text: $server)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .onChange(of: server) { _, _ in probed = nil }
                SecureField("Zugangsschlüssel des Servers", text: $token)
                    .onChange(of: token) { _, _ in probed = nil }
                Button("Verbindung prüfen", action: probe)
                    .disabled(server.isEmpty || token.isEmpty || busy)
                if let probed {
                    Text(probed ? "✔ Server erreicht – dort liegen schon Daten." : "✔ Server erreicht – noch leer, Ihre Daten werden dort angelegt.")
                        .font(.footnote).foregroundStyle(Theme.accent)
                }
                if let probeError { Text(probeError).font(.footnote).foregroundStyle(Theme.warn) }
                if probed != nil {
                    TextField("Gerätename", text: $deviceName)
                    SecureField(probed == true ? "Passwort des Speicherorts" : "Neues Passwort", text: $password)
                    if probed == false { SecureField("Passwort wiederholen", text: $password2) }
                    Toggle("SSH-Schlüssel mit teilen", isOn: $includeKeys)
                    Button(probed == true ? "Gerät registrieren" : "Speicherort anlegen", action: register)
                        .disabled(!valid || busy)
                    if busy { ProgressView() }
                    if let error { Text(error).font(.footnote).foregroundStyle(Theme.danger) }
                }
            }
        } header: {
            Text("Gemeinsamer Speicherort – Sync-Server")
        } footer: {
            Text("Alle registrierten Geräte – Windows, Mac, iPad, iPhone – teilen über den Sync-Server von Remotes! Commander auf dem Docker-Host (Port 8797, zu Hause oder über Tailscale) Hosts, Gruppen, Snippets, Verlauf, Schlüssel und SSH-Konfiguration. Dort liegt nur eine verschlüsselte Datei; ohne Verbindung arbeiten Sie mit der Kopie hier weiter. Im Heimnetz die https-Adresse des Servers eintragen; http ist nur über Tailscale gedacht. Den Zugangsschlüssel legt der Betreiber des Servers fest.")
        }
        .onAppear {
            if server.isEmpty { server = sync.config.server }
            if deviceName.isEmpty { deviceName = sync.config.deviceName }
        }
    }

    private var valid: Bool {
        password.count >= 8 && (probed == true || password == password2) && !deviceName.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private func changeAccess() {
        busy = true
        accessError = nil
        let (newServer, newToken) = (server, token)
        Task {
            let why = await sync.changeAccess(server: newServer, token: newToken.isEmpty ? sync.currentToken : newToken)
            busy = false
            accessError = why
            if why == nil {
                accessOpen = false
                token = ""
            }
        }
    }

    private func probe() {
        busy = true
        probeError = nil
        Task {
            do {
                probed = try await SyncEngine.probe(server: server, token: token)
            } catch {
                probeError = error.localizedDescription
            }
            busy = false
        }
    }

    private func register() {
        busy = true
        error = nil
        Task {
            if let e = await sync.register(server: server, token: token, password: password, deviceName: deviceName, includeKeys: includeKeys) {
                error = e
            } else {
                password = ""
                password2 = ""
            }
            busy = false
        }
    }
}

struct SnippetImportSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    var onDone: (Int) -> Void
    @State private var text = ""
    @State private var group = "Importiert"
    @State private var keepGroups = true
    @State private var picking = false

    var body: some View {
        let found = SnippetImport.parse(text)
        let fresh = found.filter { f in !app.vault.snippets.contains { $0.command.trimmingCharacters(in: .whitespaces) == f.command.trimmingCharacters(in: .whitespaces) } }
        NavigationStack {
            Form {
                Section {
                    TextEditor(text: $text)
                        .font(.system(.footnote, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 160)
                    Button("Datei wählen …") { picking = true }
                } header: {
                    Text("Text einfügen oder Datei wählen")
                } footer: {
                    Text("Eine Zeile je Befehl, „Name: Befehl“, oder „# Name“ über mehrzeiligen Befehlen; dazu JSON und Tabellen (CSV).")
                }
                Section {
                    TextField("Kategorie", text: $group)
                    Toggle("Kategorien aus der Datei behalten", isOn: $keepGroups)
                }
                Section("\(found.count) erkannt, \(fresh.count) neu") {
                    ForEach(Array(found.prefix(50).enumerated()), id: \.offset) { _, f in
                        VStack(alignment: .leading) {
                            Text(f.name).font(.subheadline.weight(.medium))
                            Text(f.command).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                }
            }
            .navigationTitle("Snippets importieren")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Übernehmen") {
                        for f in fresh {
                            let g = keepGroups && !f.group.isEmpty ? f.group : group
                            app.vault.snippets.append(Snippet(id: app.vault.newId(), name: f.name, command: f.command, group: g))
                        }
                        app.save()
                        dismiss()
                        onDone(fresh.count)
                    }
                    .disabled(fresh.isEmpty)
                }
            }
            .fileImporter(isPresented: $picking, allowedContentTypes: [.item]) { result in
                if case .success(let url) = result {
                    let ok = url.startAccessingSecurityScopedResource()
                    defer { if ok { url.stopAccessingSecurityScopedResource() } }
                    if let d = try? Data(contentsOf: url) { text = String(decoding: d, as: UTF8.self) }
                }
            }
        }
    }
}
