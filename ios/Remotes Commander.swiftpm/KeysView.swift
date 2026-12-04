import SwiftUI
import UIKit
import CryptoKit
import Citadel

struct KeysView: View {
    @EnvironmentObject var app: AppState
    @EnvironmentObject var sync: SyncEngine
    @State private var showGenerate = false
    @State private var showImport = false
    /// The key about to be marked as retired, waiting for the "yes".
    @State private var retiring: StoredKey?
    /// The shared key someone tried to delete: it would come back at the next sync.
    @State private var deletingShared: StoredKey?

    private func verdict(_ k: StoredKey) -> KeyMarks.Verdict {
        KeyMarks.verdict(app.vault.keyMarks, fingerprint: k.fingerprint, device: sync.config.deviceId)
    }

    private func isShared(_ k: StoredKey) -> Bool {
        verdict(k) == .free && KeyShare.contains(k.fingerprint)
    }

    private func delete(_ k: StoredKey) {
        // A shared key deleted only here would be back after the next sync.
        if sync.config.enabled && isShared(k) {
            deletingShared = k
        } else {
            app.deleteKey(k.name)
        }
    }

    private static func day(_ at: UInt64) -> String {
        let f = DateFormatter()
        f.dateFormat = "dd.MM.yyyy"
        return f.string(from: Date(timeIntervalSince1970: TimeInterval(at)))
    }

    var body: some View {
        NavigationStack {
            List {
                if app.keys.isEmpty {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Keine Schlüssel").font(.headline)
                            Text("Erzeugen Sie einen neuen Schlüssel, fügen Sie einen ein, oder lesen Sie ein Backup vom PC ein.")
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 6)
                    }
                }
                ForEach(app.keys) { k in
                    VStack(alignment: .leading, spacing: 3) {
                        Text(k.name).font(.body.weight(.medium))
                        Text("\(k.kind) · \(k.comment.isEmpty ? "kein Kommentar" : k.comment)")
                            .font(.caption).foregroundStyle(.secondary)
                        Text(k.fingerprint).font(.system(.caption2, design: .monospaced)).foregroundStyle(.secondary)
                        switch verdict(k) {
                        case .homeHere:
                            Text("Bleibt nur auf diesem Gerät – wird nicht geteilt").font(.caption2).foregroundStyle(.secondary)
                        case .retired, .elsewhere:
                            Text("Wird beim nächsten Abgleich entfernt").font(.caption2).foregroundStyle(Theme.warn)
                        case .free:
                            Text(isShared(k) ? "Wird mit Ihren Geräten geteilt" : "Nur auf diesem Gerät")
                                .font(.caption2).foregroundStyle(isShared(k) ? Theme.accent : .secondary)
                        }
                    }
                    .contextMenu {
                        Button("Öffentlichen Schlüssel kopieren", systemImage: "doc.on.doc") {
                            UIPasteboard.general.string = k.publicKey
                        }
                        ShareLink(item: k.publicKey) { Label("Öffentlichen Schlüssel teilen", systemImage: "square.and.arrow.up") }
                        if isShared(k) {
                            Button("Nicht mehr teilen", systemImage: "iphone.slash") {
                                app.shareKey(k, on: false, device: sync.config.deviceId, deviceName: sync.config.deviceName)
                            }
                        } else {
                            Button("Mit meinen Geräten teilen", systemImage: "arrow.triangle.2.circlepath") {
                                app.shareKey(k, on: true, device: sync.config.deviceId, deviceName: sync.config.deviceName)
                            }
                        }
                        Button("Als veraltet markieren …", systemImage: "archivebox", role: .destructive) { retiring = k }
                        Button("Löschen", systemImage: "trash", role: .destructive) { delete(k) }
                    }
                    .swipeActions {
                        Button("Löschen", role: .destructive) { delete(k) }
                        Button("Veraltet") { retiring = k }.tint(.orange)
                        Button("Kopieren") { UIPasteboard.general.string = k.publicKey }.tint(.blue)
                    }
                }
                let retired = app.vault.keyMarks.filter { $0.state == KeyMarks.retired }
                if !retired.isEmpty {
                    Section {
                        ForEach(retired, id: \.fingerprint) { m in
                            VStack(alignment: .leading, spacing: 3) {
                                Text(m.name.isEmpty ? "ohne Namen" : m.name).font(.body.weight(.medium))
                                Text(m.fingerprint).font(.system(.caption2, design: .monospaced)).foregroundStyle(.secondary)
                                Text("\(Self.day(m.at)) · \(m.by.isEmpty ? "unbekanntes Gerät" : m.by)").font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                    } header: {
                        Text("Veraltete Schlüssel")
                    } footer: {
                        Text("Ein veralteter Schlüssel wird von keinem Gerät mehr übernommen und überall entfernt – auch von einem Gerät, das lange nicht abgeglichen hat.")
                    }
                }
                Section {
                    Text("Private Schlüssel bleiben im Schlüsselbund dieses Geräts. Den öffentlichen Schlüssel tragen Sie auf dem Server in ~/.ssh/authorized_keys ein.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Schlüssel")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button("Neuen Schlüssel erzeugen", systemImage: "wand.and.stars") { showGenerate = true }
                        Button("Schlüssel einfügen", systemImage: "doc.on.clipboard") { showImport = true }
                    } label: {
                        Image(systemName: "plus")
                    }
                }
            }
            .sheet(isPresented: $showGenerate) { GenerateKeySheet() }
            .sheet(isPresented: $showImport) { ImportKeySheet() }
            .confirmationDialog(
                "„\(retiring?.name ?? "")“ als veraltet markieren?",
                isPresented: Binding(get: { retiring != nil }, set: { if !$0 { retiring = nil } }),
                titleVisibility: .visible
            ) {
                Button("Als veraltet markieren", role: .destructive) {
                    if let k = retiring { app.retireKey(k, device: sync.config.deviceId, deviceName: sync.config.deviceName) }
                    retiring = nil
                }
                Button("Abbrechen", role: .cancel) { retiring = nil }
            } message: {
                Text("Kein Gerät übernimmt den Schlüssel mehr, und jedes entfernt seine Kopie beim nächsten Abgleich – dieses Gerät sofort. Das lässt sich nicht zurücknehmen. Auf den Servern bleibt der öffentliche Teil eingetragen, bis er dort ausgetragen wird.")
            }
            .confirmationDialog(
                "„\(deletingShared?.name ?? "")“ wird geteilt",
                isPresented: Binding(get: { deletingShared != nil }, set: { if !$0 { deletingShared = nil } }),
                titleVisibility: .visible
            ) {
                Button("Als veraltet markieren (überall entfernen)", role: .destructive) {
                    if let k = deletingShared { app.retireKey(k, device: sync.config.deviceId, deviceName: sync.config.deviceName) }
                    deletingShared = nil
                }
                Button("Abbrechen", role: .cancel) { deletingShared = nil }
            } message: {
                Text("Nur hier gelöscht käme der Schlüssel beim nächsten Abgleich von den anderen Geräten zurück. Soll er überall verschwinden, markieren Sie ihn als veraltet.")
            }
        }
    }
}

struct GenerateKeySheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @State private var name = "id_ed25519"
    @State private var comment = ""

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $name).textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField("Kommentar, z. B. ich@ipad", text: $comment).textInputAutocapitalization(.never)
                Section {
                    Text("Ed25519 – modern, kurz und von allen aktuellen Servern unterstützt.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                if app.key(named: name) != nil {
                    Text("Ein Schlüssel mit diesem Namen existiert bereits.").foregroundStyle(Theme.warn)
                }
            }
            .navigationTitle("Neuer Schlüssel")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Erzeugen") {
                        app.addKey(KeyGen.ed25519(name: name.trimmingCharacters(in: .whitespaces), comment: comment))
                        dismiss()
                    }
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || app.key(named: name) != nil)
                }
            }
        }
    }
}

struct ImportKeySheet: View {
    @EnvironmentObject var app: AppState
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var privateKey = ""
    @State private var publicKey = ""
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $name).textInputAutocapitalization(.never).autocorrectionDisabled()
                Section("Privater Schlüssel (OpenSSH-Format)") {
                    TextEditor(text: $privateKey)
                        .font(.system(.caption, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 140)
                }
                Section {
                    TextField("ssh-ed25519 AAAA… oder ssh-rsa AAAA…", text: $publicKey, axis: .vertical)
                        .font(.system(.caption, design: .monospaced))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } header: {
                    Text("Öffentlicher Schlüssel")
                } footer: {
                    Text("Bei Ed25519 kann das Feld leer bleiben – er wird dann berechnet.")
                }
                if let error {
                    Text(error).foregroundStyle(Theme.danger)
                }
            }
            .navigationTitle("Schlüssel einfügen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Abbrechen") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Speichern", action: save)
                        .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || privateKey.isEmpty)
                }
            }
        }
    }

    private func save() {
        var pub = publicKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if pub.isEmpty {
            // Derive the public half of an Ed25519 key.
            guard let priv = try? Curve25519.Signing.PrivateKey(sshEd25519: privateKey) else {
                error = "Der Schlüssel konnte nicht gelesen werden. Bitte den öffentlichen Schlüssel dazu einfügen."
                return
            }
            var blob = Data()
            blob.sshString("ssh-ed25519")
            blob.sshString(priv.publicKey.rawRepresentation)
            pub = "ssh-ed25519 " + blob.base64EncodedString()
        }
        app.addKey(StoredKey(name: name.trimmingCharacters(in: .whitespaces), privateKey: privateKey, publicKey: pub))
        dismiss()
    }
}

struct HistoryView: View {
    @EnvironmentObject var app: AppState

    var body: some View {
        NavigationStack {
            List {
                if app.vault.history.isEmpty {
                    Text("Ihre Verbindungen erscheinen hier.").foregroundStyle(.secondary)
                }
                ForEach(Array(app.vault.history.enumerated()), id: \.offset) { _, e in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(e.hostLabel).font(.body.weight(.medium))
                        Text("\(e.kind) · \(e.target) · \(ago(e.time))").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle("Verlauf")
            .toolbar {
                if !app.vault.history.isEmpty {
                    Button("Leeren", role: .destructive) {
                        app.vault.clearHistory()
                        app.save()
                    }
                }
            }
        }
    }
}
