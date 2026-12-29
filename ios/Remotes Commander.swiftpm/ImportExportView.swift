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
            HausFormular {
                SyncSection()

                Section {
                    Button { showCreate = true } label: { Label(tr("Backup erstellen …", "Create backup …"), systemImage: "lock.doc") }
                    Button { showPicker = true } label: { Label(tr("Backup einlesen …", "Import backup …"), systemImage: "square.and.arrow.down") }
                } header: {
                    Text(tr("Sicherung in einer Datei", "Backup in one file"))
                } footer: {
                    HausFuss(tr("Hosts mit Gruppen, Snippets, Portweiterleitungen, Einstellungen, Verlauf, SSH-Schlüssel und SSH-Konfiguration in einer Datei mit Passwort – lesbar in Remotes! Commander für Windows, Mac, Linux, iPad und iPhone. Gespeichert wird dort, wo Sie es im Dialog wählen (z. B. „Auf meinem iPhone“, iCloud Drive oder ein Netzlaufwerk).", "Hosts with groups, snippets, port forwardings, settings, history, SSH keys and SSH configuration in one file with a password – readable in Remotes! Commander for Windows, Mac, Linux, iPad and iPhone. It is saved wherever you choose in the dialog (e.g. “On My iPhone”, iCloud Drive or a network drive)."))
                }

                Section {
                    Button { showSnippets = true } label: { Label(tr("Snippets importieren …", "Import snippets …"), systemImage: "text.badge.plus") }
                } header: {
                    Text(tr("Einzelnes übernehmen", "Import individual items"))
                } footer: {
                    HausFuss(tr("Aus einer Datei oder eingefügtem Text (Liste, CSV, JSON).", "From a file or pasted text (list, CSV, JSON)."))
                }

                Section(tr("Speicherorte", "Storage locations")) {
                    LabeledContent(tr("Daten der App", "App data"), value: tr("im App-Speicher dieses Geräts", "in this device's app storage"))
                    LabeledContent(tr("SSH-Schlüssel", "SSH keys"), value: tr("im Schlüsselbund (nur dieses Gerät)", "in the keychain (this device only)"))
                    LabeledContent("Hosts / Snippets", value: "\(app.vault.hosts.count) / \(app.vault.snippets.count)")
                    LabeledContent(tr("Schlüssel", "Keys"), value: "\(app.keys.count)")
                }
            }
            .navigationTitle(tr("Sicherung & Sync", "Backup & sync"))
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
                    message = tr("Speichern fehlgeschlagen: \(e.localizedDescription)", "Saving failed: \(e.localizedDescription)")
                } else if case .success(let url) = result {
                    message = tr("Backup gespeichert: \(url.lastPathComponent)", "Backup saved: \(url.lastPathComponent)")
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
                        message = tr("Die Datei konnte nicht gelesen werden.", "The file could not be read.")
                    }
                case .failure(let e):
                    message = e.localizedDescription
                }
            }
            .sheet(item: $importItem) { item in
                ReadBackupSheet(data: item.data) { summary in message = summary }
            }
            .sheet(isPresented: $showSnippets) {
                SnippetImportSheet { n in message = tr("\(n) Snippets übernommen.", "\(n) snippets imported.") }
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
    @State private var disconnecting = false
    @State private var removing: SyncDevice?
    @State private var accessError: String?

    var body: some View {
        HausKopf {
            let lage = sync.lage
            HausLage(zustand: lage.zustand, satz: lage.satz, zeile: lage.zeile,
                     punkte: sync.config.enabled && (sync.isError || sync.offline || lage.zustand == .gruen) && !sync.status.isEmpty && sync.status != lage.satz ? [sync.status] : [])
            if sync.config.enabled {
                Button { sync.syncNow() } label: {
                    HStack(spacing: 10) {
                        if sync.running { ProgressView().controlSize(.small).tint(Haus.aufMint) }
                        Text(sync.running ? tr("Gleicht ab …", "Syncing …") : tr("Jetzt synchronisieren", "Sync now"))
                    }
                }
                .buttonStyle(.hauptBreit)
                .disabled(sync.running)
            }
        }
        Section {
            if sync.config.enabled {
                LabeledContent("Server", value: sync.config.server)
                if MiniHTTP.plainOutsideATunnel(sync.config.server) {
                    Text(tr("Unverschlüsselter Weg (http) außerhalb von Tailscale: Der Zugangsschlüssel ist unterwegs lesbar. Besser die https-Adresse des Servers eintragen.", "Unencrypted route (http) outside Tailscale: the access key can be read in transit. Better enter the server's https address."))
                        .font(.footnote).foregroundStyle(Theme.warn)
                }
                DisclosureGroup(tr("Adresse oder Zugangsschlüssel ändern", "Change address or access key"), isExpanded: $accessOpen) {
                    TextField(tr("Server-Adresse", "Server address"), text: $server, prompt: Text("https://…")).beschriftet(tr("Server-Adresse", "Server address"))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .keyboardType(.URL)
                    SecureField(tr("Zugangsschlüssel", "Access key"), text: $token, prompt: Text(tr("leer: bleibt", "empty: unchanged"))).beschriftet(tr("Zugangsschlüssel", "Access key"))
                    if MiniHTTP.plainOutsideATunnel(server) {
                        Text(tr("http ohne Tailscale: unverschlüsselt.", "http without Tailscale: unencrypted.")).font(.footnote).foregroundStyle(Theme.warn)
                    }
                    Button(tr("Prüfen und übernehmen", "Check and apply"), action: changeAccess)
                        .disabled(server.trimmingCharacters(in: .whitespaces).isEmpty || busy || sync.running)
                    if busy { ProgressView() }
                    if let accessError { Text(accessError).font(.footnote).foregroundStyle(Theme.warn) }
                    Text(tr("Für den Umzug auf https oder einen erneuerten Schlüssel. Das Gerät bleibt registriert, es wird nichts neu angelegt.", "For moving to https or a renewed key. The device stays registered; nothing is created anew."))
                        .font(.footnote).foregroundStyle(Haus.leise)
                }
                ForEach(sync.devices) { d in
                    HStack(spacing: 12) {
                        Image(systemName: d.platform == "ios" ? "iphone" : d.platform == "macos" ? "laptopcomputer" : "desktopcomputer").foregroundStyle(Haus.leise).frame(width: 26)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(d.name).foregroundStyle(Haus.text)
                            if d.id == sync.config.deviceId { Text(tr("dieses Gerät", "this device")).font(.footnote).foregroundStyle(Haus.leise) }
                        }
                        Spacer(minLength: 8)
                        Text(ago(d.lastSeen)).font(.footnote).foregroundStyle(Haus.leise)
                    }
                    .swipeActions {
                        if d.id != sync.config.deviceId {
                            Button(tr("Entfernen", "Remove")) { removing = d }.tint(Haus.rot)
                        }
                    }
                    .contextMenu {
                        if d.id != sync.config.deviceId {
                            Button(tr("Aus der Liste entfernen", "Remove from the list"), systemImage: "trash", role: .destructive) { removing = d }
                        }
                    }
                }
                if !sync.conflicts.isEmpty {
                    DisclosureGroup(tr("Unterschiedlich geändert (\(sync.conflicts.count))", "Changed differently (\(sync.conflicts.count))")) {
                        Text(tr("Diese Felder wurden auf zwei Geräten verschieden geändert, bevor sie sich abgleichen konnten. Es gilt der Stand vom gemeinsamen Speicherort; was hier stand, steht daneben – außer bei Kennwörtern, Notizen und Befehlen, die nur genannt werden.", "These fields were changed differently on two devices before they could sync. The version from the shared storage location applies; what was here is shown next to it – except for passwords, notes and commands, which are only named."))
                            .font(.footnote).foregroundStyle(Haus.leise)
                        ForEach(sync.conflicts) { c in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(c.headline).font(.subheadline)
                                Text("\(c.detail) · \(ago(c.time))").font(.footnote).foregroundStyle(Haus.leise)
                            }
                        }
                        Button(tr("Liste leeren", "Clear list")) { sync.clearConflicts() }
                    }
                }
                Toggle(tr("SSH-Schlüssel mit teilen", "Also share SSH keys"), isOn: Binding(get: { sync.config.includeKeys }, set: { sync.setIncludeKeys($0) }))
                    .alert(tr("Gerät entfernen?", "Remove device?"), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), presenting: removing) { d in
                        Button(tr("Entfernen", "Remove"), role: .destructive) { sync.removeDevice(d.id) }
                        Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
                    } message: { d in
                        Text(tr("„\(d.name)“ verschwindet aus der Liste. Ein Gerät, das noch in Gebrauch ist, trägt sich beim nächsten Abgleich wieder ein.", "“\(d.name)” disappears from the list. A device still in use registers again at its next sync."))
                    }
                Button(tr("Vom Sync-Server trennen …", "Disconnect from the sync server …"), role: .destructive) { disconnecting = true }
                    .alert(tr("Vom Sync-Server trennen?", "Disconnect from the sync server?"), isPresented: $disconnecting) {
                        Button(tr("Trennen", "Disconnect"), role: .destructive) { sync.disconnect() }
                        Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
                    } message: {
                        Text(tr("Die Daten auf diesem Gerät bleiben. Zum erneuten Verbinden brauchen Sie Zugangsschlüssel und Passwort des Speicherorts.", "The data on this device stays. To connect again you need the access key and the password of the storage location."))
                    }
            } else {
                if sync.isError && !sync.status.isEmpty {
                    Label { Text(sync.status) } icon: { HausForm(.gelb) }.font(.subheadline)
                }
                TextField(tr("Server-Adresse", "Server address"), text: $server, prompt: Text("https://…")).beschriftet(tr("Server-Adresse", "Server address"))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .onChange(of: server) { _, _ in probed = nil }
                if MiniHTTP.plainOutsideATunnel(server) {
                    Text(tr("http ohne Tailscale: unverschlüsselt. Der Zugangsschlüssel ist unterwegs lesbar.", "http without Tailscale: unencrypted. The access key can be read in transit.")).font(.footnote).foregroundStyle(Theme.warn)
                }
                SecureField(tr("Zugangsschlüssel des Servers", "Server access key"), text: $token, prompt: Text(verbatim: "")).beschriftet(tr("Zugangsschlüssel des Servers", "Server access key"))
                    .onChange(of: token) { _, _ in probed = nil }
                Button(tr("Verbindung prüfen", "Check connection"), action: probe)
                    .disabled(server.isEmpty || token.isEmpty || busy)
                if let probed {
                    Text(probed ? tr("✔ Server erreicht – dort liegen schon Daten.", "✔ Server reached – data already exists there.") : tr("✔ Server erreicht – noch leer, Ihre Daten werden dort angelegt.", "✔ Server reached – still empty, your data will be created there."))
                        .font(.footnote).foregroundStyle(Theme.accent)
                }
                if let probeError { Text(probeError).font(.footnote).foregroundStyle(Theme.warn) }
                if probed != nil {
                    TextField(tr("Gerätename", "Device name"), text: $deviceName, prompt: Text(verbatim: "")).beschriftet(tr("Gerätename", "Device name"))
                    SecureField(probed == true ? tr("Passwort des Speicherorts", "Storage location password") : tr("Neues Passwort", "New password"), text: $password, prompt: Text(verbatim: "")).beschriftet(probed == true ? tr("Passwort des Speicherorts", "Storage location password") : tr("Neues Passwort", "New password"))
                    if probed == false { SecureField(tr("Passwort wiederholen", "Repeat password"), text: $password2, prompt: Text(verbatim: "")).beschriftet(tr("Passwort wiederholen", "Repeat password")) }
                    Toggle(tr("SSH-Schlüssel mit teilen", "Also share SSH keys"), isOn: $includeKeys)
                    Button(probed == true ? tr("Gerät registrieren", "Register device") : tr("Speicherort anlegen", "Create storage location"), action: register)
                        .disabled(!valid || busy)
                    if busy { ProgressView() }
                    if let error { Text(error).font(.footnote).foregroundStyle(Haus.rotText) }
                }
            }
        } header: {
            Text(tr("Gemeinsamer Speicherort – Sync-Server", "Shared storage location – sync server"))
        } footer: {
            HausFuss(tr("Alle registrierten Geräte – Windows, Mac, iPad, iPhone – teilen über den Sync-Server von Remotes! Commander auf dem Docker-Host (Port 8797, zu Hause oder über Tailscale) Hosts, Gruppen, Snippets, Verlauf, Schlüssel und SSH-Konfiguration. Dort liegt nur eine verschlüsselte Datei; ohne Verbindung arbeiten Sie mit der Kopie hier weiter. Im Heimnetz die https-Adresse des Servers eintragen; http ist nur über Tailscale gedacht. Den Zugangsschlüssel legt der Betreiber des Servers fest.", "All registered devices – Windows, Mac, iPad, iPhone – share hosts, groups, snippets, history, keys and SSH configuration through the Remotes! Commander sync server on the Docker host (port 8797, at home or over Tailscale). Only an encrypted file is stored there; without a connection you keep working with the copy here. On the home network, enter the server's https address; http is only meant for use over Tailscale. The access key is in the infrastructure vault."))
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
    @State private var group = tr("Importiert", "Imported")
    @State private var keepGroups = true
    @State private var picking = false

    var body: some View {
        let found = SnippetImport.parse(text)
        let fresh = found.filter { f in !app.vault.snippets.contains { $0.command.trimmingCharacters(in: .whitespaces) == f.command.trimmingCharacters(in: .whitespaces) } }
        NavigationStack {
            HausFormular {
                Section {
                    TextEditor(text: $text)
                        .font(.footnote.monospaced())
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 160)
                    Button(tr("Datei wählen …", "Choose file …")) { picking = true }
                } header: {
                    Text(tr("Text einfügen oder Datei wählen", "Paste text or choose a file"))
                } footer: {
                    HausFuss(tr("Eine Zeile je Befehl, „Name: Befehl“, oder „# Name“ über mehrzeiligen Befehlen; dazu JSON und Tabellen (CSV).", "One line per command, “Name: command”, or “# Name” above multi-line commands; also JSON and tables (CSV)."))
                }
                Section {
                    TextField(tr("Kategorie", "Category"), text: $group, prompt: Text(verbatim: "")).beschriftet(tr("Kategorie", "Category"))
                    Toggle(tr("Kategorien aus der Datei behalten", "Keep categories from the file"), isOn: $keepGroups)
                }
                Section(tr("\(found.count) erkannt, \(fresh.count) neu", "\(found.count) found, \(fresh.count) new")) {
                    ForEach(Array(found.prefix(50).enumerated()), id: \.offset) { _, f in
                        VStack(alignment: .leading) {
                            Text(f.name).font(.subheadline.weight(.medium))
                            Text(f.command).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(2)
                        }
                    }
                }
            }
            .navigationTitle(tr("Snippets importieren", "Import snippets"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Übernehmen", "Import")) {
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
