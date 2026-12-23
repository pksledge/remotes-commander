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
    /// The key about to be deleted: the private half is nowhere else.
    @State private var deleting: StoredKey?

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
            deleting = k
        }
    }

    private static func day(_ at: UInt64) -> String {
        let f = DateFormatter()
        f.dateFormat = tr("dd.MM.yyyy", "yyyy-MM-dd")
        return f.string(from: Date(timeIntervalSince1970: TimeInterval(at)))
    }

    private func mark(_ symbol: String, _ text: String) -> some View {
        Label(text, systemImage: symbol).font(.footnote).foregroundStyle(Haus.leise)
    }

    var body: some View {
        NavigationStack {
            HausListe {
                if app.keys.isEmpty {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(tr("Keine Schlüssel", "No keys")).font(.headline)
                            Text(tr("Erzeugen Sie einen neuen Schlüssel, fügen Sie einen ein, oder lesen Sie ein Backup vom PC ein.", "Generate a new key, paste one, or import a backup from the PC."))
                                .foregroundStyle(Haus.leise)
                            Button(tr("Schlüssel erzeugen", "Generate key")) { showGenerate = true }.buttonStyle(.haupt).padding(.top, 8)
                        }
                        .padding(.vertical, 6)
                    }
                }
                ForEach(app.keys) { k in
                    HStack(alignment: .top, spacing: 12) {
                    HausBild(symbol: "key")
                    VStack(alignment: .leading, spacing: 4) {
                        Text(k.name).font(.body.weight(.medium)).foregroundStyle(Haus.text)
                        Text(tr("\(k.kind) · \(k.comment.isEmpty ? "kein Kommentar" : k.comment)", "\(k.kind) · \(k.comment.isEmpty ? "no comment" : k.comment)"))
                            .font(.footnote).foregroundStyle(Haus.leise)
                        Text(k.fingerprint).font(.footnote.monospaced()).foregroundStyle(Haus.sehrLeise).lineLimit(1).truncationMode(.middle)
                        switch verdict(k) {
                        case .homeHere:
                            mark("lock.iphone", tr("Bleibt nur auf diesem Gerät – wird nicht geteilt", "Stays on this device only – not shared"))
                        case .retired, .elsewhere:
                            Label { Text(tr("Wird beim nächsten Abgleich entfernt", "Will be removed at the next sync")) } icon: { HausForm(.gelb) }.font(.footnote)
                        case .free:
                            if isShared(k) {
                                mark("arrow.triangle.2.circlepath", tr("Wird mit Ihren Geräten geteilt", "Shared with your devices"))
                            } else {
                                mark("iphone", tr("Nur auf diesem Gerät", "Only on this device"))
                            }
                        }
                    }
                    Spacer(minLength: 0)
                    }
                    .padding(.vertical, 4)
                    .contentShape(Rectangle())
                    .contextMenu {
                        Button(tr("Öffentlichen Schlüssel kopieren", "Copy public key"), systemImage: "doc.on.doc") {
                            UIPasteboard.general.string = k.publicKey
                        }
                        ShareLink(item: k.publicKey) { Label(tr("Öffentlichen Schlüssel teilen", "Share public key"), systemImage: "square.and.arrow.up") }
                        if isShared(k) {
                            Button(tr("Nicht mehr teilen", "Stop sharing"), systemImage: "iphone.slash") {
                                app.shareKey(k, on: false, device: sync.config.deviceId, deviceName: sync.config.deviceName)
                            }
                        } else {
                            Button(tr("Mit meinen Geräten teilen", "Share with my devices"), systemImage: "arrow.triangle.2.circlepath") {
                                app.shareKey(k, on: true, device: sync.config.deviceId, deviceName: sync.config.deviceName)
                            }
                        }
                        Button(tr("Als veraltet markieren …", "Mark as obsolete …"), systemImage: "archivebox", role: .destructive) { retiring = k }
                        Button(tr("Löschen …", "Delete …"), systemImage: "trash", role: .destructive) { delete(k) }
                    }
                    .swipeActions(allowsFullSwipe: false) {
                        Button(tr("Löschen", "Delete")) { delete(k) }.tint(Theme.danger)
                        Button(tr("Veraltet", "Obsolete")) { retiring = k }.tint(Theme.warn)
                        Button(tr("Kopieren", "Copy")) { UIPasteboard.general.string = k.publicKey }.tint(Haus.grau)
                    }
                }
                let retired = app.vault.keyMarks.filter { $0.state == KeyMarks.retired }
                if !retired.isEmpty {
                    Section {
                        ForEach(retired, id: \.fingerprint) { m in
                            VStack(alignment: .leading, spacing: 3) {
                                Text(m.name.isEmpty ? tr("ohne Namen", "unnamed") : m.name).font(.body.weight(.medium))
                                Text(m.fingerprint).font(.footnote.monospaced()).foregroundStyle(Haus.leise)
                                Text(tr("\(Self.day(m.at)) · \(m.by.isEmpty ? "unbekanntes Gerät" : m.by)", "\(Self.day(m.at)) · \(m.by.isEmpty ? "unknown device" : m.by)")).font(.footnote).foregroundStyle(Haus.leise)
                            }
                        }
                    } header: {
                        Text(tr("Veraltete Schlüssel", "Obsolete keys"))
                    } footer: {
                        HausFuss(tr("Ein veralteter Schlüssel wird von keinem Gerät mehr übernommen und überall entfernt – auch von einem Gerät, das lange nicht abgeglichen hat.", "An obsolete key is no longer accepted by any device and is removed everywhere – even from a device that has not synced for a long time."))
                    }
                }
                Section {
                    Text(tr("Private Schlüssel bleiben im Schlüsselbund dieses Geräts. Den öffentlichen Schlüssel tragen Sie auf dem Server in ~/.ssh/authorized_keys ein.", "Private keys stay in this device's keychain. Add the public key to ~/.ssh/authorized_keys on the server."))
                        .font(.footnote).foregroundStyle(Haus.leise)
                }
            }
            .navigationTitle(tr("Schlüssel", "Keys"))
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button(tr("Neuen Schlüssel erzeugen", "Generate new key"), systemImage: "wand.and.stars") { showGenerate = true }
                        Button(tr("Schlüssel einfügen", "Paste key"), systemImage: "doc.on.clipboard") { showImport = true }
                    } label: {
                        Label(tr("Neuer Schlüssel", "New key"), systemImage: "plus")
                    }
                }
            }
            .sheet(isPresented: $showGenerate) { GenerateKeySheet() }
            .sheet(isPresented: $showImport) { ImportKeySheet() }
            .alert(
                tr("Schlüssel „\(deleting?.name ?? "")“ löschen?", "Delete key “\(deleting?.name ?? "")”?"),
                isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })
            ) {
                Button(tr("Löschen", "Delete"), role: .destructive) {
                    if let k = deleting { app.deleteKey(k.name) }
                    deleting = nil
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) { deleting = nil }
            } message: {
                Text(tr("Der private Schlüssel wird von diesem Gerät gelöscht. Ohne Backup lässt er sich nicht wiederherstellen.", "The private key is deleted from this device. Without a backup it cannot be restored."))
            }
            .alert(
                tr("„\(retiring?.name ?? "")“ als veraltet markieren?", "Mark “\(retiring?.name ?? "")” as obsolete?"),
                isPresented: Binding(get: { retiring != nil }, set: { if !$0 { retiring = nil } })
            ) {
                Button(tr("Als veraltet markieren", "Mark as obsolete"), role: .destructive) {
                    if let k = retiring { app.retireKey(k, device: sync.config.deviceId, deviceName: sync.config.deviceName) }
                    retiring = nil
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) { retiring = nil }
            } message: {
                Text(tr("Kein Gerät übernimmt den Schlüssel mehr, und jedes entfernt seine Kopie beim nächsten Abgleich – dieses Gerät sofort. Das lässt sich nicht zurücknehmen. Auf den Servern bleibt der öffentliche Teil eingetragen, bis er dort ausgetragen wird.", "No device accepts the key any more, and each removes its copy at the next sync – this device right away. This cannot be undone. The public part stays on the servers until it is removed there."))
            }
            .alert(
                tr("„\(deletingShared?.name ?? "")“ wird geteilt", "“\(deletingShared?.name ?? "")” is shared"),
                isPresented: Binding(get: { deletingShared != nil }, set: { if !$0 { deletingShared = nil } })
            ) {
                Button(tr("Als veraltet markieren (überall entfernen)", "Mark as obsolete (remove everywhere)"), role: .destructive) {
                    if let k = deletingShared { app.retireKey(k, device: sync.config.deviceId, deviceName: sync.config.deviceName) }
                    deletingShared = nil
                }
                Button(tr("Abbrechen", "Cancel"), role: .cancel) { deletingShared = nil }
            } message: {
                Text(tr("Nur hier gelöscht käme der Schlüssel beim nächsten Abgleich von den anderen Geräten zurück. Soll er überall verschwinden, markieren Sie ihn als veraltet.", "If deleted only here, the key would come back from the other devices at the next sync. To remove it everywhere, mark it as obsolete."))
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
            HausFormular {
                TextField("Name", text: $name, prompt: Text(verbatim: "")).beschriftet("Name").textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField(tr("Kommentar", "Comment"), text: $comment, prompt: Text(tr("z. B. ich@ipad", "e.g. me@ipad"))).beschriftet(tr("Kommentar", "Comment")).textInputAutocapitalization(.never)
                Section {
                    Text(tr("Ed25519 – modern, kurz und von allen aktuellen Servern unterstützt.", "Ed25519 – modern, short and supported by all current servers."))
                        .font(.footnote).foregroundStyle(Haus.leise)
                }
                if app.key(named: name) != nil {
                    Text(tr("Ein Schlüssel mit diesem Namen existiert bereits.", "A key with this name already exists.")).foregroundStyle(Theme.warn)
                }
            }
            .navigationTitle(tr("Neuer Schlüssel", "New key"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Erzeugen", "Generate")) {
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
            HausFormular {
                TextField("Name", text: $name, prompt: Text(verbatim: "")).beschriftet("Name").textInputAutocapitalization(.never).autocorrectionDisabled()
                Section(tr("Privater Schlüssel (OpenSSH-Format)", "Private key (OpenSSH format)")) {
                    TextEditor(text: $privateKey)
                        .font(.footnote.monospaced())
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .frame(minHeight: 140)
                }
                Section {
                    TextField(tr("ssh-ed25519 AAAA… oder ssh-rsa AAAA…", "ssh-ed25519 AAAA… or ssh-rsa AAAA…"), text: $publicKey, axis: .vertical)
                        .font(.footnote.monospaced())
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } header: {
                    Text(tr("Öffentlicher Schlüssel", "Public key"))
                } footer: {
                    HausFuss(tr("Bei Ed25519 kann das Feld leer bleiben – er wird dann berechnet.", "For Ed25519 this field can stay empty – the public key is then calculated."))
                }
                if let error {
                    Text(error).foregroundStyle(Haus.rotText)
                }
            }
            .navigationTitle(tr("Schlüssel einfügen", "Paste key"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Speichern", "Save"), action: save)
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
                error = tr("Der Schlüssel konnte nicht gelesen werden. Bitte den öffentlichen Schlüssel dazu einfügen.", "The key could not be read. Please paste the matching public key as well.")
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
    var body: some View {
        NavigationStack { HistoryList() }
    }
}

/// The page itself, for a place that has a navigation of its own (the settings on the iPhone).
struct HistoryList: View {
    @EnvironmentObject var app: AppState
    @State private var most = 30
    @State private var clearing = false

    /// The entries by day, newest first as they are kept.
    private var days: [(title: String, entries: [(offset: Int, element: HistoryEntry)])] {
        var out: [(title: String, entries: [(offset: Int, element: HistoryEntry)])] = []
        for e in app.vault.history.enumerated().prefix(most) {
            let title = Self.day(e.element.time)
            if out.last?.title == title { out[out.count - 1].entries.append(e) } else { out.append((title, [e])) }
        }
        return out
    }

    private static func day(_ time: UInt64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(time))
        if Calendar.current.isDateInToday(date) { return tr("Heute", "Today") }
        if Calendar.current.isDateInYesterday(date) { return tr("Gestern", "Yesterday") }
        return date.formatted(.dateTime.weekday(.wide).day().month(.wide).locale(Language.locale))
    }

    var body: some View {
        HausListe {
            if app.vault.history.isEmpty {
                Text(tr("Ihre Verbindungen erscheinen hier.", "Your connections appear here.")).foregroundStyle(Haus.leise)
            }
            ForEach(days, id: \.entries.first!.offset) { day in
                Section {
                    ForEach(day.entries, id: \.offset) { _, e in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(e.hostLabel).font(.body.weight(.medium)).foregroundStyle(Haus.text)
                                Text("\(tr(e.kind)) · \(tr(e.target))").font(.footnote).foregroundStyle(Haus.leise)
                            }
                            Spacer(minLength: 8)
                            Text(Date(timeIntervalSince1970: TimeInterval(e.time)).formatted(.dateTime.hour().minute().locale(Language.locale)))
                                .font(.footnote).monospacedDigit().foregroundStyle(Haus.leise)
                        }
                        .accessibilityElement(children: .combine)
                    }
                } header: {
                    Text(day.title).textCase(nil)
                }
            }
            if app.vault.history.count > most {
                Button(tr("Weitere \(app.vault.history.count - most) zeigen", "Show \(app.vault.history.count - most) more")) { most = app.vault.history.count }.foregroundStyle(Haus.mint)
            }
        }
        .navigationTitle(tr("Verlauf", "History"))
        .toolbar {
            if !app.vault.history.isEmpty {
                Button(tr("Leeren", "Clear")) { clearing = true }
            }
        }
        .alert(tr("Verlauf leeren?", "Clear the history?"), isPresented: $clearing) {
            Button(tr("Leeren", "Clear"), role: .destructive) {
                app.vault.clearHistory()
                app.save()
            }
            Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
        }
    }
}
