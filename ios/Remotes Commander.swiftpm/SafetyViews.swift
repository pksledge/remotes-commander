import SwiftUI

// "Sicherheit und Freigaben" in the settings, the card about the encrypted storage, what a
// backup brings in, and the page that stands in for the app while its data can't be read.

/// A switch or choice with its one sentence under it.
private struct Explained<Control: View>: View {
    let text: String
    @ViewBuilder let control: Control

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            control
            Text(text).font(.footnote).foregroundStyle(Haus.leise).fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }
}

/// What a Remote Desktop computer may use, for a host or for new hosts.
struct RdpShareToggles: View {
    @Binding var share: RdpShare

    var body: some View {
        Toggle(tr("Zwischenablage", "Clipboard"), isOn: $share.clipboard)
        Toggle(tr("Laufwerke", "Drives"), isOn: $share.drives)
        Toggle(tr("Geräte", "Devices"), isOn: $share.devices)
        Toggle("USB", isOn: $share.usb)
        Toggle(tr("Smartcards", "Smart cards"), isOn: $share.smartcards)
    }
}

struct SafetySection: View {
    @EnvironmentObject var app: AppState
    @EnvironmentObject var lock: AppLock

    private func choice<V>(_ key: WritableKeyPath<Safety, V>) -> Binding<V> {
        Binding(get: { app.vault.safety[keyPath: key] }, set: { app.vault.safety[keyPath: key] = $0; app.save() })
    }

    var body: some View {
        Section {
            Explained(text: lock.available
                      ? tr("Fragt beim Öffnen und bei jeder Rückkehr zur App. Im App-Umschalter ist dann nichts zu sehen.", "Asks when the app opens and whenever you return to it. Nothing is visible in the app switcher then.")
                      : tr("Auf diesem Gerät ist weder Face ID/Touch ID noch ein Gerätecode eingerichtet.", "Neither Face ID/Touch ID nor a passcode is set up on this device.")) {
                Toggle(tr("Mit \(lock.methodName) schützen", "Protect with \(lock.methodName)"), isOn: $lock.enabled)
                    .disabled(!lock.available)
            }
            Explained(text: tr("Beim ersten Kontakt den Fingerabdruck zeigen und fragen. Ein geänderter Schlüssel wird nie still angenommen.", "Show the fingerprint and ask on first contact. A changed key is never accepted silently.")) {
                Picker(tr("Neue SSH-Server", "New SSH servers"), selection: Binding(
                    get: { app.vault.safety.acceptsNewServers },
                    set: { app.vault.safety.sshNewHosts = $0 ? "accept" : ""; app.save() }
                )) {
                    Text(tr("Nachfragen", "Ask")).tag(false)
                    Text(tr("Still annehmen", "Accept silently")).tag(true)
                }
            }
            DisclosureGroup {
                RdpShareToggles(share: choice(\.rdpShareNew))
                Text(tr("Auf iPhone und iPad gibt es nur die Zwischenablage; das Übrige gilt am Rechner.", "On iPhone and iPad there is only the clipboard; the rest applies on the computer.")).font(.footnote).foregroundStyle(Haus.leise)
            } label: {
                Explained(text: tr("Was der entfernte Rechner von diesem Gerät benutzen darf. Vorhandene Hosts behalten ihre Freigaben.", "What the remote computer may use of this device. Existing hosts keep their sharing.")) {
                    Text(tr("Remotedesktop: Freigaben für neue Hosts", "Remote Desktop: sharing for new hosts"))
                }
            }
            Explained(text: tr("Was dort kopiert wird, kommt hierher; von iPhone und iPad geht Text nur auf Knopfdruck hinüber. Je Host anders einstellbar.", "What is copied there comes here; from iPhone and iPad, text only goes across when you tap the button. Can be set differently for each host.")) {
                Picker(tr("VNC-Zwischenablage", "VNC clipboard"), selection: Binding(
                    get: { app.vault.safety.vncClipboard(for: "") },
                    set: { app.vault.safety.vncClipboard = $0 == .in ? "" : $0.rawValue; app.save() }
                )) {
                    ForEach(VncClipboard.allCases, id: \.self) { Text($0.label).tag($0) }
                }
            }
            Explained(text: tr("Wenn der Server nicht bestätigen kann, dass es der richtige Rechner ist. Ohne eigene Wahl: abbrechen, wenn ein Schlüssel eingetragen ist, sonst nachfragen.", "When the server cannot confirm that it is the right computer. Without a choice of your own: stop if a key is entered, otherwise ask.")) {
                Picker(tr("RustDesk ohne geprüften Schlüssel", "RustDesk without a checked key"), selection: choice(\.rustdeskUnproven)) {
                    Text(tr("Vorgabe", "Default")).tag("")
                    ForEach(Unproven.allCases, id: \.self) { Text($0.label).tag($0.rawValue) }
                }
            }
            Explained(text: tr("Zeigt vor dem Übernehmen eines Backups, was dazukommt.", "Shows what will be added before a backup is imported.")) {
                Toggle(tr("Übersicht beim Einlesen", "Overview when importing"), isOn: Binding(
                    get: { !app.vault.safety.importOverviewOff },
                    set: { app.vault.safety.importOverviewOff = !$0; app.save() }
                ))
            }
            Explained(text: tr("Vaultwarden-Konten, deren Kennwort sich zu schnell durchprobieren lässt, werden sonst abgelehnt.", "Otherwise, Vaultwarden accounts whose password can be tried through too quickly are refused.")) {
                Toggle(tr("Tresor mit schwacher Verschlüsselung zulassen", "Allow a vault with weak encryption"), isOn: choice(\.weakVaultOk))
            }
        } header: {
            Text(tr("Sicherheit und Freigaben", "Security and sharing"))
        } footer: {
            HausFuss(tr("Gilt nur für dieses Gerät.", "Applies to this device only."))
        }
        StorageCard()
    }
}

/// The hosts are encrypted now: are they all there? The file of before goes only from here.
struct StorageCard: View {
    @EnvironmentObject var app: AppState
    @State private var removing = false
    @State private var trouble: String?

    var body: some View {
        if app.store.plainLeft {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    Label { Text(tr("Kennwörter sind jetzt verschlüsselt gespeichert – sind alle Hosts da?", "Passwords are now stored encrypted – are all hosts there?")).font(.body.weight(.semibold)) } icon: { Image(systemName: "lock.fill").foregroundStyle(Haus.mint) }
                    Text(tr("Hosts auf diesem Gerät: \(app.vault.hosts.count), eigene Snippets: \(app.vault.snippets.count). Bis Sie das bestätigen, bleibt die alte Datei liegen.", "Hosts on this device: \(app.vault.hosts.count), snippets of your own: \(app.vault.snippets.count). The old file stays until you confirm.")).font(.footnote).foregroundStyle(Haus.leise)
                }
                .padding(.vertical, 2)
                Button(tr("Ja, alte Datei entfernen", "Yes, remove the old file")) { removing = true }
                    .alert(tr("Alte Datei entfernen?", "Remove the old file?"), isPresented: $removing) {
                        Button(tr("Entfernen", "Remove"), role: .destructive) { trouble = app.forgetPlain() }
                        Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
                    } message: {
                        Text(tr("Danach gibt es auf diesem Gerät nur noch die verschlüsselte Datei. Das lässt sich nicht rückgängig machen.", "After that, only the encrypted file remains on this device. This cannot be undone."))
                    }
                Button(tr("Zurück zur alten Speicherung", "Back to the old storage")) { trouble = app.unsealNow() }
                if let trouble { Text(trouble).font(.footnote).foregroundStyle(Theme.warn) }
            }
        } else if app.store.staysPlain || app.sealTrouble != nil {
            Section {
                Explained(text: app.sealTrouble.map { tr("Das Verschlüsseln ging nicht: \($0)", "Encrypting did not work: \($0)") }
                          ?? tr("Hosts und Kennwörter liegen in einer Datei, die nur der iOS-Datenschutz schützt.", "Hosts and passwords are in a file that only iOS data protection protects.")) {
                    Button(tr("Kennwörter verschlüsselt speichern", "Store passwords encrypted")) { app.sealNow() }
                }
                if let trouble { Text(trouble).font(.footnote).foregroundStyle(Theme.warn) }
            }
        }
    }
}

/// In place of the app while its data is there but can't be read.
struct VaultTroubleView: View {
    @EnvironmentObject var app: AppState
    let trouble: VaultTrouble
    @State private var asking = false

    private var beginsAnew: Bool { trouble == .noKey || trouble == .damaged }

    var body: some View {
        HausHinweis(zustand: .gelb, symbol: "lock.trianglebadge.exclamationmark", titel: tr("Die Hosts lassen sich nicht öffnen", "The hosts cannot be opened"),
                    text: trouble.text + "\n\n" + tr("Es wird nichts überschrieben und nichts abgeglichen.", "Nothing is overwritten and nothing is synced.")) {
            Button(tr("Erneut versuchen", "Try again")) { app.readAgain() }.buttonStyle(.haupt)
            if beginsAnew {
                Button(app.store.plainLeft ? tr("Alte Datei verwenden …", "Use the old file …") : tr("Neu beginnen …", "Start anew …")) { asking = true }
                    .buttonStyle(.neben)
                    .alert(app.store.plainLeft ? tr("Alte Datei verwenden?", "Use the old file?") : tr("Neu beginnen?", "Start anew?"), isPresented: $asking) {
                        Button(app.store.plainLeft ? tr("Verwenden", "Use") : tr("Neu beginnen", "Start anew")) { app.setAside() }
                        Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
                    } message: {
                        Text(app.store.plainLeft
                             ? tr("Es gilt dann der Stand von vor der Umstellung. Die jetzige Datei bleibt unter anderem Namen liegen.", "The state from before the change then applies. The current file is kept under another name.")
                             : tr("Die App beginnt ohne Hosts; sie kommen über ein Backup oder den Abgleich zurück. Die unlesbare Datei bleibt unter anderem Namen liegen.", "The app starts without hosts; they come back through a backup or the sync. The unreadable file is kept under another name."))
                    }
            }
        }
        .background(Haus.grund.ignoresSafeArea())
    }
}

extension SSHConfig.Reach {
    var text: String {
        switch self {
        case .all: return tr("Gilt für alle Verbindungen.", "Applies to every connection.")
        case .condition: return tr("Gilt unter einer Bedingung (Match).", "Applies on a condition (Match).")
        case .runs(let words):
            let w = words.joined(separator: ", ")
            return tr("Kann Programme starten oder andere Dateien einlesen: \(w)", "Can start programs or read other files: \(w)")
        }
    }
}

/// What a backup brings in, before it is taken. `whole` false: only the entries that are
/// always asked about.
struct ImportReview: View {
    let plan: ImportPlan
    let replace: Bool
    let whole: Bool
    @Binding var taken: Set<Int>

    private var empty: Bool {
        plan.hosts.isEmpty && plan.snippets.isEmpty && plan.rules.isEmpty && plan.keys.isEmpty && plan.config.isEmpty && plan.servers.isEmpty
    }

    var body: some View {
        if whole {
            Section {
                if empty { Text(tr("Alles aus diesem Backup ist hier schon vorhanden.", "Everything in this backup is already here.")) }
                group("Hosts", plan.hosts.map { ($0.displayName, $0.address) })
                group("Snippets", plan.snippets.map { ($0.name, $0.command) })
                group(tr("Portweiterleitungen", "Port forwardings"), plan.rules.map { ($0.label, $0.describe) })
                group(tr("SSH-Schlüssel", "SSH keys"), plan.keys.map { ($0, "") })
                group(tr("SSH-Einträge", "SSH entries"), plan.config.map { ($0.title, "") })
                group(tr("Bekannte Server", "Known servers"), plan.servers.map { ($0, "") })
                if plan.serversChanged > 0 {
                    Label { Text(tr("Server mit anderem Schlüssel als hier gemerkt: \(plan.serversChanged)", "Servers with a different key than remembered here: \(plan.serversChanged)")) } icon: { HausForm(.gelb) }.font(.subheadline)
                }
            } header: {
                Text(replace ? tr("Das kommt aus dem Backup", "This comes from the backup") : tr("Das kommt dazu", "This will be added"))
            } footer: {
                if replace {
                    HausFuss(tr("Hosts, Snippets und Portweiterleitungen auf diesem Gerät werden dadurch ersetzt.", "Hosts, snippets and port forwardings on this device are replaced by these."))
                } else if plan.hostsHere > 0 {
                    HausFuss(tr("Schon vorhandene Hosts: \(plan.hostsHere). Sie bleiben, wie sie sind.", "Hosts already here: \(plan.hostsHere). They stay as they are."))
                }
            }
        }
        if !plan.asked.isEmpty {
            Section {
                ForEach(plan.asked) { e in
                    VStack(alignment: .leading, spacing: 6) {
                        Toggle(isOn: Binding(get: { taken.contains(e.id) }, set: { if $0 { taken.insert(e.id) } else { taken.remove(e.id) } })) {
                            Text(e.title).font(.body.monospaced())
                        }
                        ForEach(e.reach.map(\.text), id: \.self) { t in
                            Label { Text(t) } icon: { HausForm(.gelb) }.font(.footnote).foregroundStyle(Haus.leise)
                        }
                        Text(e.text).font(.footnote.monospaced()).foregroundStyle(Haus.leise).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(10)
                            .background { RoundedRectangle(cornerRadius: 8).fill(Haus.flaeche) }
                    }
                    .padding(.vertical, 2)
                }
            } header: {
                Text(tr("SSH-Einträge, einzeln bestätigen", "SSH entries, confirm one by one"))
            } footer: {
                HausFuss(tr("Diese Einträge wirken über einen einzelnen Server hinaus. Nur einschalten, was Sie kennen.", "These entries reach beyond a single server. Only switch on what you know."))
            }
        }
    }

    @ViewBuilder
    private func group(_ name: String, _ rows: [(String, String)]) -> some View {
        if !rows.isEmpty {
            DisclosureGroup {
                ForEach(rows.indices, id: \.self) { i in
                    VStack(alignment: .leading, spacing: 1) {
                        Text(rows[i].0).font(.subheadline)
                        if !rows[i].1.isEmpty { Text(rows[i].1).font(.footnote.monospaced()).foregroundStyle(Haus.leise).lineLimit(3) }
                    }
                }
            } label: {
                LabeledContent(name, value: "\(rows.count)")
            }
        }
    }
}
