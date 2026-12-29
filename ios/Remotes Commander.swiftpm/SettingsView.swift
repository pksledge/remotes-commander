import SwiftUI
import UniformTypeIdentifiers

/// The backup file for the share/save dialog.
struct BackupDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.data] }
    var data: Data

    init(data: Data) {
        self.data = data
    }

    init(configuration: ReadConfiguration) throws {
        data = configuration.file.regularFileContents ?? Data()
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}

struct SettingsView: View {
    /// On the iPhone the history has no tab of its own; true opens it right away.
    var history = false
    @EnvironmentObject var app: AppState
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var path: [AppSection] = []
    @State private var showCreate = false
    @State private var showPicker = false
    @State private var importItem: ImportItem?
    @State private var exportDoc: BackupDocument?
    @State private var showExporter = false
    @State private var message: String?
    @State private var language = Language.chosen
    /// Remote Desktop (RdpScreen.swift reads the same keys).
    @AppStorage("rc.rdpTon") private var rdpSound = true
    @AppStorage("rc.rdpScharf") private var rdpSharp = true
    /// The Weckhost (WakeRelay.relayId), 0 = ask the first time.
    @State private var wakeRelay: UInt64 = WakeRelay.relayId ?? 0

    var body: some View {
        NavigationStack(path: $path) {
            HausFormular {
                if sizeClass == .compact {
                    Section {
                        NavigationLink(value: AppSection.history) { Label(tr("Verlauf", "History"), systemImage: "clock").foregroundStyle(Haus.text) }
                    }
                }
                Section {
                    // Both words, so that it can be found in either language.
                    Picker("Sprache · Language", selection: $language) {
                        ForEach(Language.allCases) { Text($0.label).tag($0) }
                    }
                    .onChange(of: language) { _, new in Language.choose(new) }
                } footer: {
                    HausFuss(tr("Gilt nur für dieses Gerät. Fenster des Systems, etwa zum Wählen einer Datei, folgen beim nächsten Start der App.", "Applies to this device only. System windows, such as the file picker, follow the next time the app starts."))
                }

                Section("Terminal") {
                    Stepper(value: Binding(
                        get: { app.vault.terminalFontSize > 7 ? app.vault.terminalFontSize : 14 },
                        set: { app.vault.terminalFontSize = $0; app.save() }
                    ), in: 9...28, step: 1) {
                        Text(tr("Schriftgröße: \(Int(app.vault.terminalFontSize > 7 ? app.vault.terminalFontSize : 14)) pt", "Font size: \(Int(app.vault.terminalFontSize > 7 ? app.vault.terminalFontSize : 14)) pt"))
                    }
                    Toggle(tr("Verlauf führen", "Keep history"), isOn: Binding(
                        get: { !app.vault.historyOff },
                        set: { app.vault.historyOff = !$0; app.save() }
                    ))
                }

                Section {
                    Picker(tr("Weckhost", "Wake host"), selection: Binding(
                        get: { wakeRelay },
                        set: { wakeRelay = $0; WakeRelay.relayId = $0 == 0 ? nil : $0 }
                    )) {
                        Text(tr("Beim ersten Mal fragen", "Ask the first time")).tag(UInt64(0))
                        ForEach(WakeRelay.candidates(app)) { h in
                            Text(h.displayName).tag(h.id)
                        }
                    }
                } header: {
                    Text(tr("Aufwecken", "Wake"))
                } footer: {
                        HausFuss(tr("Rechner im Ruhezustand weckt der Weckhost: ein Rechner im Heimnetz, der per SSH ein Weckpaket sendet. Er braucht python3 und ist nur im Heimnetz erreichbar.", "Sleeping computers are woken by the wake host: a computer on the home network that sends a wake packet, started over SSH. It needs python3 and is only reachable on the home network."))
                }

                TresorSettings()

                Section {
                    Toggle(tr("Ton vom entfernten Rechner", "Sound from the remote computer"), isOn: $rdpSound)
                    Toggle(tr("Scharfes Bild", "Sharp picture"), isOn: $rdpSharp)
                } header: {
                    Text(tr("Remotedesktop", "Remote Desktop"))
                } footer: {
                    HausFuss(tr("„Scharfes Bild“ fordert den Windows-Desktop in den echten Bildpunkten dieses Bildschirms an und lässt Windows entsprechend größer zeichnen: Text bleibt so groß wie bisher, wirkt aber gestochen scharf. Bei Linux-Rechnern mit xrdp wird dabei alles kleiner – dann ausschalten. Beides gilt ab der nächsten Verbindung.", "“Sharp picture” requests the Windows desktop in this screen's real pixels and has Windows draw everything larger to match: text stays the same size but looks crisp. On Linux computers with xrdp everything gets smaller instead – turn it off there. Both settings apply from the next connection."))
                }

                Section {
                    if BackgroundKeeper.possible {
                        Toggle(tr("Im Hintergrund offen halten", "Keep open in the background"), isOn: $app.keepInBackground)
                        if app.keepInBackground && app.keeper.denied {
                            Text(tr("Der Standortzugriff ist abgelehnt. Erlauben Sie ihn in den iOS-Einstellungen unter Remotes! Commander › Standort, sonst bleibt der Schalter ohne Wirkung.", "Location access is denied. Allow it in the iOS Settings under Remotes! Commander › Location, otherwise this switch has no effect."))
                                .font(.footnote).foregroundStyle(Theme.warn)
                        }
                    }
                } header: {
                    Text(tr("SSH-Verbindungen", "SSH connections"))
                } footer: {
                    HausFuss(BackgroundKeeper.possible
                         ? tr("iOS hält eine App im Hintergrund nach etwa einer halben Minute an und schließt dann ihre Verbindungen. Remotes! Commander verbindet sich beim Zurückkehren von selbst neu. Mit dem Schalter bleiben die Verbindungen auch länger offen: Solange eine Sitzung läuft, lässt sich die App dafür den Standort melden (blaue Anzeige oben, etwas mehr Akkuverbrauch). Der Standort wird weder gespeichert noch übertragen. Laufende Befehle sichert unabhängig davon „In tmux ausführen“ im Menü der Sitzung.", "iOS suspends an app in the background after about half a minute and then closes its connections. Remotes! Commander reconnects on its own when you return. With this switch the connections stay open longer: while a session is running, the app has iOS report the location (blue indicator at the top, slightly higher battery use). The location is neither stored nor transmitted. Independently of this, “Run in tmux” in the session's menu keeps running commands safe.")
                         : tr("iOS hält eine App im Hintergrund nach etwa einer halben Minute an und schließt dann ihre Verbindungen. Remotes! Commander verbindet sich beim Zurückkehren von selbst neu. Laufende Befehle sichert „In tmux ausführen“ im Menü der Sitzung.", "iOS suspends an app in the background after about half a minute and then closes its connections. Remotes! Commander reconnects on its own when you return. “Run in tmux” in the session's menu keeps running commands safe."))
                }

                SafetySection()

                Section {
                    Button {
                        showCreate = true
                    } label: {
                        Label(tr("Backup erstellen …", "Create backup …"), systemImage: "lock.doc")
                    }
                    Button {
                        showPicker = true
                    } label: {
                        Label(tr("Backup einlesen …", "Import backup …"), systemImage: "square.and.arrow.down")
                    }
                } header: {
                    Text(tr("Verschlüsseltes Backup", "Encrypted backup"))
                } footer: {
                    HausFuss(tr("Hosts, Snippets, Einstellungen, Verlauf, SSH-Schlüssel und SSH-Konfiguration in einer passwortgeschützten Datei – dieselbe Datei wie in Remotes! Commander für Windows, Mac und Linux, in beide Richtungen.", "Hosts, snippets, settings, history, SSH keys and SSH configuration in one password-protected file – the same file as in Remotes! Commander for Windows, Mac and Linux, in both directions."))
                }

                Section(tr("Gespeichert auf diesem Gerät", "Stored on this device")) {
                    LabeledContent("Hosts", value: "\(app.vault.hosts.count)")
                    LabeledContent(tr("Eigene Snippets", "Your own snippets"), value: "\(app.vault.snippets.count)")
                    LabeledContent(tr("Schlüssel", "Keys"), value: "\(app.keys.count)")
                    LabeledContent(tr("SSH-Konfiguration", "SSH configuration"), value: app.sshConfig.isEmpty ? tr("keine", "none") : tr("\(SSHConfig.blocks(app.sshConfig).filter { !$0.names.isEmpty }.count) Einträge", "\(SSHConfig.blocks(app.sshConfig).filter { !$0.names.isEmpty }.count) entries"))
                    LabeledContent(tr("Bekannte Server", "Known servers"), value: "\(app.knownHosts.split(separator: "\n").count)")
                }

                if !app.vault.forwards.isEmpty {
                    Section {
                        ForEach(app.vault.forwards) { f in
                            VStack(alignment: .leading) {
                                Text(f.label)
                                Text(f.describe).font(.footnote).foregroundStyle(Haus.leise)
                            }
                        }
                    } header: {
                        Text(tr("Portweiterleitungen (vom PC)", "Port forwardings (from the PC)"))
                    } footer: {
                        HausFuss(tr("Werden mit dem Backup weitergegeben. Auf iOS laufen sie nicht, weil iOS Verbindungen im Hintergrund beendet.", "Passed on with the backup. They do not run on iOS because iOS ends connections in the background."))
                    }
                }

                Section(tr("Über", "About")) {
                    LabeledContent("Remotes! Commander", value: tr("\(SyncEngine.appVersion) für iPad und iPhone", "\(SyncEngine.appVersion) for iPad and iPhone"))
                    LabeledContent(tr("Verschlüsselung", "Encryption"), value: Backup.selfTest() ? tr("geprüft", "verified") : tr("Fehler!", "Error!"))
                    Text(tr("Kennwörter liegen nur verschlüsselt auf diesem Gerät (iOS-Datenschutz) und im passwortgeschützten Backup.", "Passwords are stored only in encrypted form on this device (iOS data protection) and in the password-protected backup.")).font(.footnote).foregroundStyle(Haus.leise)
                }
            }
            .navigationTitle(tr("Einstellungen", "Settings"))
            .navigationDestination(for: AppSection.self) { _ in HistoryList() }
            .onAppear { if history && path.isEmpty { path = [.history] } }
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
                if case .failure(let e) = result { message = tr("Speichern fehlgeschlagen: \(e.localizedDescription)", "Saving failed: \(e.localizedDescription)") }
                else { message = tr("Backup gespeichert.", "Backup saved.") }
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
                ReadBackupSheet(data: item.data) { summary in
                    message = summary
                }
            }
            .alert("Remotes! Commander", isPresented: Binding(get: { message != nil }, set: { if !$0 { message = nil } })) {
                Button("OK") { message = nil }
            } message: {
                Text(message ?? "")
            }
        }
    }
}

struct ImportItem: Identifiable {
    let id = UUID()
    let data: Data
}

struct CreateBackupSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    var onDone: (Data) -> Void
    @State private var pw1 = ""
    @State private var pw2 = ""
    @State private var withKeys = true
    @State private var withConfig = true
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            HausFormular {
                Section {
                    SecureField(tr("Passwort", "Password"), text: $pw1, prompt: Text(verbatim: "")).beschriftet(tr("Passwort", "Password"))
                    SecureField(tr("Passwort wiederholen", "Repeat password"), text: $pw2, prompt: Text(verbatim: "")).beschriftet(tr("Passwort wiederholen", "Repeat password"))
                } footer: {
                    Text(hint).foregroundStyle(valid ? Haus.leise : Theme.warn)
                }
                Section {
                    Toggle(tr("SSH-Schlüssel (auch die privaten)", "SSH keys (including the private ones)"), isOn: $withKeys)
                    Toggle(tr("SSH-Konfiguration und bekannte Server", "SSH configuration and known servers"), isOn: $withConfig)
                }
                if let error {
                    Text(error).foregroundStyle(Haus.rotText)
                }
            }
            .navigationTitle(tr("Backup erstellen", "Create backup"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy {
                        ProgressView()
                    } else {
                        Button(tr("Weiter", "Next"), action: create).disabled(!valid)
                    }
                }
            }
        }
    }

    private var valid: Bool { pw1.count >= 8 && pw1 == pw2 }

    private var hint: String {
        if pw1.count < 8 { return tr("Mindestens 8 Zeichen.", "At least 8 characters.") }
        if pw1 != pw2 { return tr("Die Passwörter stimmen nicht überein.", "The passwords do not match.") }
        return tr("Ohne dieses Passwort lässt sich das Backup nicht mehr öffnen – gut aufbewahren.", "Without this password the backup can no longer be opened – keep it safe.")
    }

    private func create() {
        busy = true
        let contents = app.backupContents(withKeys: withKeys, withConfig: withConfig)
        let pw = pw1
        Task {
            do {
                let data = try await Task.detached { try Backup.encrypt(contents, password: pw) }.value
                dismiss()
                onDone(data)
            } catch {
                self.error = error.localizedDescription
                busy = false
            }
        }
    }
}

struct ReadBackupSheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    let data: Data
    /// Already opened (the simulator preview).
    var ready: BackupContents?
    var onDone: (String) -> Void
    @State private var pw = ""
    @State private var replace = false
    @State private var busy = false
    @State private var error: String?
    /// Opened and looked through, waiting for the yes.
    @State private var opened: BackupContents?
    @State private var plan: ImportPlan?
    /// The SSH entries that are asked about and wanted (ImportPlan.asked).
    @State private var taken: Set<Int> = []

    var body: some View {
        NavigationStack {
            HausFormular {
                if let plan {
                    ImportReview(plan: plan, replace: replace, whole: !app.vault.safety.importOverviewOff, taken: $taken)
                } else {
                Section {
                    SecureField(tr("Passwort des Backups", "Backup password"), text: $pw, prompt: Text(verbatim: "")).beschriftet(tr("Passwort des Backups", "Backup password"))
                        .onSubmit(read)
                }
                Section {
                    Picker(tr("Vorgehen", "Method"), selection: $replace) {
                        Text(tr("Zusammenführen – nur Neues hinzufügen", "Merge – add only what is new")).tag(false)
                        Text(tr("Ersetzen – Daten auf diesem Gerät ersetzen", "Replace – replace the data on this device")).tag(true)
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                } footer: {
                    HausFuss(tr("Schlüssel, SSH-Konfiguration und bekannte Server werden ergänzt – Vorhandenes wird nie überschrieben.", "Keys, SSH configuration and known servers are added – existing entries are never overwritten."))
                }
                if let error {
                    Text(error).foregroundStyle(Haus.rotText)
                }
                }
            }
            .onAppear { if let ready, opened == nil { show(ready) } }
            .navigationTitle(plan == nil ? tr("Backup einlesen", "Import backup") : tr("Übersicht", "Overview"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy {
                        ProgressView()
                    } else if opened != nil {
                        Button(tr("Übernehmen", "Import"), action: take)
                    } else {
                        Button(tr("Einlesen", "Import"), action: read).disabled(pw.isEmpty)
                    }
                }
            }
        }
    }

    private func read() {
        guard !pw.isEmpty, !busy else { return }
        busy = true
        let file = data
        let password = pw
        Task {
            do {
                let contents = try await Task.detached { try Backup.decrypt(file, password: password) }.value
                busy = false
                show(contents)
            } catch {
                self.error = error.localizedDescription
                busy = false
            }
        }
    }

    /// Shown first, unless that was switched off and nothing needs a yes of its own.
    private func show(_ contents: BackupContents) {
        let p = app.plan(contents, replace: replace)
        opened = contents
        if app.vault.safety.importOverviewOff && p.asked.isEmpty { take() } else { plan = p }
    }

    private func take() {
        guard let contents = opened else { return }
        let summary = app.apply(contents, replace: replace, taken: taken)
        dismiss()
        onDone(tr("Backup eingelesen. ", "Backup imported. ") + summary)
    }
}
