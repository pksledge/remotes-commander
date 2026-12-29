import Foundation
import SwiftUI
import UIKit

/// Everything the app knows, saved in the app's own folder (keys in the keychain).
@MainActor
final class AppState: ObservableObject {
    @Published var vault = Vault()
    @Published var keys: [StoredKey] = []
    @Published var sessions: [TerminalSession] = []
    /// Contents of the app's own ssh config and known_hosts (from backups, or learned).
    @Published var sshConfig = ""
    @Published var knownHosts = ""

    /// The app is in front. Behind it nothing can connect, so sessions wait.
    @Published private(set) var isActive = true
    private var activeSince = Date.distantPast
    /// Seconds since the app last came to the front.
    var secondsSinceActive: TimeInterval { Date().timeIntervalSince(activeSince) }
    /// The lock screen is up: the terminals take no keys.
    @Published var inputLocked = false
    /// Hosts whose sessions run in tmux on the server (kept per device).
    @Published private(set) var tmuxHosts: Set<UInt64> = []
    /// "Verbindungen im Hintergrund offen halten" (see BackgroundKeeper).
    @Published var keepInBackground = false {
        didSet {
            UserDefaults.standard.set(keepInBackground, forKey: "rc.keepInBackground")
            if keepInBackground { keeper.request() }
            sessionsChanged()
        }
    }
    let keeper = BackgroundKeeper()
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid

    private let folder: URL
    /// The files with the hosts, encrypted or as before (VaultStore.swift).
    let store: VaultStore

    /// The one app state, for shortcuts: they run in the app's process, often without a window.
    static private(set) var current: AppState?
    /// The data is there but can't be read: the device is locked (a shortcut may start the
    /// app then), the key is missing, or the file is damaged. Nothing is saved or synced
    /// until it can be read: an empty list would otherwise replace the real one.
    @Published private(set) var trouble: VaultTrouble?
    var unreadable: Bool { trouble != nil }
    /// Why the hosts could not be put into the encrypted file; they stay in the plain one.
    @Published private(set) var sealTrouble: String?
    /// Something entered could not be written to the disk. Said once, until it works again.
    private var saveFailing = false
    /// Called once the data could be read after all.
    var onReadable: (() -> Void)?
    /// A widget or a shortcut asks for a connection to this host; taken up (`wanted`) once
    /// the app is unlocked.
    @Published var asked: UInt64?
    @Published var wanted: UInt64?
    /// What Siri was last told (see `tellOutside`).
    var toldNames: [String] = []

    init() {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        folder = base.appendingPathComponent("SSH Commander", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        store = VaultStore(folder: folder)
        load()
        #if targetEnvironment(simulator)
        if ProcessInfo.processInfo.arguments.contains(AppState.workspacePreviewFlag) { loadWorkspacePreview() }
        let args = ProcessInfo.processInfo.arguments
        // "--vorschau-mac <host-id> <mac>": a MAC for one host, in memory only (not saved).
        if let j = args.firstIndex(of: "--vorschau-mac"), args.indices.contains(j + 2), let id = UInt64(args[j + 1]),
           let k = vault.hosts.firstIndex(where: { $0.id == id }) {
            vault.hosts[k].mac = args[j + 2]
        }
        #endif
        tmuxHosts = Set((UserDefaults.standard.stringArray(forKey: "rc.tmuxHosts") ?? []).compactMap { UInt64($0) })
        keepInBackground = UserDefaults.standard.bool(forKey: "rc.keepInBackground")
        Self.current = self
        tellOutside()
        NotificationCenter.default.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.readAgain() }
        }
    }

    /// Reads what was unreadable while the device was locked, and writes what could not be
    /// written then.
    func readAgain() {
        guard unreadable else {
            if saveFailing { saveQuietly() }
            return
        }
        load()
        guard !unreadable else { return }
        tellOutside()
        onReadable?()
    }

    // MARK: Staying connected

    /// Seconds between keep-alive signals; the Windows app's default of 60.
    var keepaliveSeconds: Int { vault.keepaliveSecs > 0 ? vault.keepaliveSecs : 60 }

    func usesTmux(_ host: Host) -> Bool {
        tmuxHosts.contains(host.id)
    }

    func setTmux(_ on: Bool, for host: Host) {
        if on { tmuxHosts.insert(host.id) } else { tmuxHosts.remove(host.id) }
        UserDefaults.standard.set(tmuxHosts.map(String.init), forKey: "rc.tmuxHosts")
    }

    /// Hosts that go by another id since a sync merged them (SyncMerge.hostMoves):
    /// what this device keeps about them outside the synced lists follows – the tmux
    /// switch, the hosts last ticked for a snippet, the Weckhost.
    func followHostMoves(_ moves: [UInt64: UInt64]) {
        guard !moves.isEmpty else { return }
        let moved = Set(tmuxHosts.map { moves[$0] ?? $0 })
        if moved != tmuxHosts {
            tmuxHosts = moved
            UserDefaults.standard.set(tmuxHosts.map(String.init), forKey: "rc.tmuxHosts")
        }
        for (command, ids) in vault.snippetTargets {
            var seen = Set<UInt64>()
            vault.snippetTargets[command] = ids.map { moves[$0] ?? $0 }.filter { seen.insert($0).inserted }
        }
        if let relay = WakeRelay.relayId, let to = moves[relay] {
            WakeRelay.relayId = to
        }
    }

    /// A session opened, connected or ended: the background keeper follows.
    func sessionsChanged() {
        keeper.update(wanted: keepInBackground && sessions.contains { $0.isLive })
    }

    /// The app left the screen or came back.
    func phaseChanged(_ phase: ScenePhase) {
        switch phase {
        case .background:
            isActive = false
            beginBackgroundTime()
        case .active:
            readAgain()
            endBackgroundTime()
            guard !isActive else { return }
            isActive = true
            activeSince = Date()
            sessionsChanged()
            for s in sessions { s.appBecameActive() }
        default:
            break // the Face ID prompt and the app switcher: nothing changes
        }
    }

    /// Asks iOS for the time it grants an app to finish up (about 30 seconds):
    /// a short look into another app doesn't cost the connections.
    private func beginBackgroundTime() {
        guard backgroundTask == .invalid, sessions.contains(where: { $0.isLive }) else { return }
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: tr("SSH-Sitzungen offen halten", "Keep SSH sessions open")) { [weak self] in
            // Time is up: give the task back, or iOS ends the whole app.
            MainActor.assumeIsolated { self?.endBackgroundTime() }
        }
    }

    private func endBackgroundTime() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    // MARK: Files

    private var configURL: URL { folder.appendingPathComponent("ssh_config") }
    private var knownURL: URL { folder.appendingPathComponent("known_hosts") }

    func load() {
        var stored: Data?
        do {
            stored = try store.read(.vault)
        } catch {
            trouble = error as? VaultTrouble ?? .refused(error.localizedDescription)
            return
        }
        if let data = stored {
            // A file that makes no sense is not replaced by an empty list either.
            guard var v = try? JSONDecoder.snake.decode(Vault.self, from: data) else {
                trouble = .damaged
                return
            }
            // Saved by a version before schema 9: the web pages get their numbers, and
            // the workspaces that name exactly one page are tied to it.
            let numbered = v.numberWebPages()
            vault = v
            if numbered, let data = try? JSONEncoder.snake.encode(v) { try? store.write(.vault, data) }
        } else {
            vault = Vault()
            for (name, cmd) in [(tr("Speicherplatz", "Disk space"), "df -h"), (tr("Arbeitsspeicher", "Memory"), "free -h"), (tr("Laufende Container", "Running containers"), "docker ps")] {
                vault.snippets.append(Snippet(id: vault.newId(), name: name, command: cmd))
            }
        }
        trouble = nil
        sshConfig = (try? String(contentsOf: configURL, encoding: .utf8)) ?? ""
        knownHosts = (try? String(contentsOf: knownURL, encoding: .utf8)) ?? ""
        keys = Keychain.loadAll()
        if !store.staysPlain { sealNow() }
    }

    // MARK: Encrypted or as before

    /// Puts the hosts into the encrypted file, if they aren't there yet.
    func sealNow() {
        do {
            try store.seal()
            sealTrouble = nil
        } catch {
            sealTrouble = (error as? VaultTrouble)?.text ?? error.localizedDescription
        }
        objectWillChange.send()
    }

    /// "Zurück zur alten Speicherung", with everything as it is now. Returns what went wrong.
    func unsealNow() -> String? {
        guard !unreadable else { return trouble?.text }
        defer { objectWillChange.send() }
        do {
            try store.goBack(vault: JSONEncoder.snake.encode(vault), base: store.read(.syncBase))
            return nil
        } catch {
            return (error as? VaultTrouble)?.text ?? error.localizedDescription
        }
    }

    /// "Ja, alte Datei entfernen": all hosts are there. Returns what went wrong.
    func forgetPlain() -> String? {
        defer { objectWillChange.send() }
        do {
            try store.forgetPlain()
            return nil
        } catch {
            return (error as? VaultTrouble)?.text ?? error.localizedDescription
        }
    }

    /// The data can't be read and the person goes on without it: it is kept under another
    /// name. Then counts the plain file of before, if it is still there, or a new beginning.
    func setAside() {
        do { try store.setAside() } catch {
            trouble = .refused(error.localizedDescription)
            return
        }
        readAgain()
    }

    /// Called after every local change; the sync uses it to share changes.
    var onLocalChange: (() -> Void)?

    func save() {
        saveQuietly()
        onLocalChange?()
    }

    /// Saves without telling the sync (used when the sync itself brings changes).
    /// False: not written, the last good state is still on disk.
    @discardableResult
    func saveQuietly() -> Bool {
        guard !unreadable else { return false }
        defer { tellOutside() }
        // A page added just now gets its number; a page renamed or moved to another
        // address takes the workspaces that show it along.
        var numbered = vault
        if numbered.numberWebPages() { vault = numbered }
        do {
            try store.write(.vault, JSONEncoder.snake.encode(vault))
        } catch {
            notSaved(error)
            return false
        }
        do {
            try sshConfig.write(to: configURL, atomically: true, encoding: .utf8)
            try knownHosts.write(to: knownURL, atomically: true, encoding: .utf8)
        } catch {
            notSaved(error)
            return true // the hosts themselves are written
        }
        saveFailing = false
        return true
    }

    /// Says so once. While the device is locked nothing can be written; that is made up for
    /// as soon as it is unlocked (`readAgain`), without a word.
    private func notSaved(_ error: Error) {
        let first = !saveFailing
        saveFailing = true
        guard first, UIApplication.shared.isProtectedDataAvailable else { return }
        let why = (error as? VaultTrouble)?.text ?? error.localizedDescription
        Task {
            // Not over a sheet that is just closing.
            for _ in 0..<20 {
                try? await Task.sleep(for: .milliseconds(700))
                guard saveFailing else { return }
                if let top = TopNote.top, !(top is UIAlertController) { break }
            }
            TopNote.show(tr("Nicht gespeichert", "Not saved"), tr("Die letzte Änderung konnte nicht auf diesem Gerät gesichert werden: \(why) Sie gilt, bis die App beendet wird.", "The last change could not be saved on this device: \(why) It applies until the app is closed."))
        }
    }

    // MARK: Hosts

    func upsert(_ host: Host) {
        var h = host
        if h.id == 0 { h.id = vault.newId() }
        if let i = vault.hosts.firstIndex(where: { $0.id == h.id }) {
            vault.hosts[i] = h
        } else {
            vault.hosts.append(h)
        }
        save()
    }

    func deleteHost(_ id: UInt64) {
        vault.hosts.removeAll { $0.id == id }
        save()
    }

    // MARK: Snippets

    func upsert(_ snippet: Snippet) {
        var s = snippet
        if s.id == 0 { s.id = vault.newId() }
        if s.name.trimmingCharacters(in: .whitespaces).isEmpty {
            s.name = String(s.command.split(separator: "\n").first?.prefix(30) ?? "")
        }
        if let i = vault.snippets.firstIndex(where: { $0.id == s.id }) {
            vault.snippets[i] = s
        } else {
            vault.snippets.append(s)
        }
        save()
    }

    func deleteSnippet(_ id: UInt64) {
        vault.snippets.removeAll { $0.id == id }
        save()
    }

    // MARK: Keys

    func addKey(_ key: StoredKey) {
        Keychain.save(key)
        keys = Keychain.loadAll()
    }

    func deleteKey(_ name: String) {
        Keychain.delete(name)
        keys = Keychain.loadAll()
    }

    /// Does what the marks say on this device: keys that are retired or belong to
    /// another device leave the keychain. Returns their names.
    @discardableResult
    func followKeyMarks(device: String) -> [String] {
        let marks = vault.keyMarks
        guard !marks.isEmpty else { return [] }
        let gone = keys.filter { KeyMarks.removesHere(marks, fingerprint: $0.fingerprint, device: device) }
        for k in gone { Keychain.delete(k.name) }
        KeyShare.prune(marks, device: device)
        if !gone.isEmpty { keys = Keychain.loadAll() }
        return gone.map(\.name)
    }

    /// "Mit meinen Geräten teilen" / "Nicht mehr teilen". Not sharing any more makes
    /// this device the key's home: it stays here, the other devices remove their copy.
    func shareKey(_ k: StoredKey, on: Bool, device: String, deviceName: String) {
        let fp = k.fingerprint
        guard KeyMarks.valid(fp) else { return }
        KeyShare.set(fp, on: on)
        // Sharing a key that was never marked needs no mark; taking a mark back does.
        // Without the sync set up this device has no id to be the key's home with: then
        // only its own list changes.
        if (!on && !device.isEmpty) || (on && vault.keyMarks.contains(where: { $0.fingerprint == fp })) {
            KeyMarks.set(&vault.keyMarks, KeyMark(fingerprint: fp, name: k.name, state: on ? KeyMarks.shared : KeyMarks.local,
                                                  home: on ? "" : device, at: now(), by: deviceName))
        }
        objectWillChange.send()
        save()
    }

    /// Marks a key as retired and removes it here at once. For good: no device takes it
    /// in again.
    func retireKey(_ k: StoredKey, device: String, deviceName: String) {
        let fp = k.fingerprint
        guard KeyMarks.valid(fp) else { return }
        KeyMarks.set(&vault.keyMarks, KeyMark(fingerprint: fp, name: k.name, state: KeyMarks.retired, at: now(), by: deviceName))
        followKeyMarks(device: device)
        save()
    }

    func key(named name: String) -> StoredKey? {
        keys.first { $0.name.lowercased() == name.lowercased() }
    }

    // MARK: Sessions

    func openSession(for host: Host) -> TerminalSession {
        let s = TerminalSession(host: host, app: self)
        sessions.append(s)
        if let i = vault.hosts.firstIndex(where: { $0.id == host.id }) {
            vault.hosts[i].lastConnected = now()
        }
        vault.log(host.displayName, host.subtitle, "SSH")
        save()
        sessionsChanged()
        return s
    }

    /// A session to the host really stood (signed in): "Letzte Sitzung", as distinct
    /// from the last attempt.
    func noteStood(_ host: Host) {
        guard let i = vault.hosts.firstIndex(where: { $0.id == host.id }) else { return }
        vault.hosts[i].lastOk = now()
        save()
    }

    /// Notes a connection that isn't an SSH session (a web page, another app).
    func noteConnection(_ host: Host, target: String, kind: String) {
        if let i = vault.hosts.firstIndex(where: { $0.id == host.id }) {
            vault.hosts[i].lastConnected = now()
        }
        vault.log(host.displayName, target, kind)
        save()
    }

    func session(_ id: UUID) -> TerminalSession? {
        sessions.first { $0.id == id }
    }

    func closeSession(_ id: UUID) {
        session(id)?.disconnect()
        sessions.removeAll { $0.id == id }
        sessionsChanged()
    }

    func learnHostKey(_ line: String) {
        // Two connections opened at the same moment may both have asked for it.
        guard !knownHosts.components(separatedBy: "\n").contains(line) else { return }
        if !knownHosts.isEmpty && !knownHosts.hasSuffix("\n") { knownHosts += "\n" }
        knownHosts += line + "\n"
        save()
    }

    // MARK: Backup

    func backupContents(withKeys: Bool, withConfig: Bool) -> BackupContents {
        var c = BackupContents()
        c.vault = vault
        c.vault.safety = Safety() // this device's own choices
        if withKeys {
            c.keys = keys.map { KeyFile(name: $0.name, privateKey: $0.privateKey, publicKey: $0.publicKey) }
        }
        if withConfig {
            c.sshConfig = sshConfig.isEmpty ? nil : sshConfig
            c.knownHosts = knownHosts.isEmpty ? nil : knownHosts
        }
        return c
    }

    /// What the backup would bring in, for looking at it first.
    func plan(_ c: BackupContents, replace: Bool) -> ImportPlan {
        ImportPlan(c, vault: vault, keys: keys.map { ($0.name, $0.publicKey) }, sshConfig: sshConfig, knownHosts: knownHosts, replace: replace)
    }

    /// Brings in a backup; returns a short summary. `taken`: the entries of its SSH
    /// configuration that were asked about and are wanted; the others stay out.
    func apply(_ c: BackupContents, replace: Bool, taken: Set<Int> = []) -> String {
        var c = c
        c.sshConfig = plan(c, replace: replace).sifted(c.sshConfig, taken: taken)
        let keysAdded = importKeys(c.keys ?? [])
        return applyRest(c, replace: replace, keysAdded: keysAdded)
    }

    /// Adds key pairs to the keychain; an existing key is never overwritten
    /// (a different one with the same name is saved as name_import).
    @discardableResult
    func importKeys(_ incoming: [KeyFile]) -> Int {
        var keysAdded = 0
        // A retired key is not taken in again, wherever it comes from (the sync, a backup).
        for k in incoming where KeyMarks.verdict(vault.keyMarks, fingerprint: KeyMarks.fingerprint(k.publicKey), device: "") != .retired {
            let base = k.name.filter { $0.isLetter || $0.isNumber || "-_.".contains($0) }
            guard !base.isEmpty else { continue }
            var name = base
            var n = 1
            while let existing = key(named: name), existing.privateKey.trimmingCharacters(in: .whitespacesAndNewlines)
                    != k.privateKey.trimmingCharacters(in: .whitespacesAndNewlines) {
                name = n == 1 ? "\(base)_import" : "\(base)_import\(n)"
                n += 1
            }
            if key(named: name) == nil {
                Keychain.save(StoredKey(name: name, privateKey: k.privateKey, publicKey: k.publicKey))
                keysAdded += 1
            }
        }
        keys = Keychain.loadAll()
        return keysAdded
    }

    private func applyRest(_ c: BackupContents, replace: Bool, keysAdded: Int) -> String {
        var configAdded = 0
        if let cfg = c.sshConfig, !cfg.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            if sshConfig.isEmpty {
                sshConfig = cfg
                configAdded = SSHConfig.blocks(cfg).filter { !$0.names.isEmpty }.count
            } else {
                (sshConfig, configAdded) = SSHConfig.merge(existing: sshConfig, incoming: cfg)
            }
        }
        var knownAdded = 0
        if let kh = c.knownHosts {
            (knownHosts, knownAdded) = KnownHosts.mergeLines(existing: knownHosts, incoming: kh)
        }

        let summary: String
        if replace {
            var v = c.vault
            let maxId = (v.hosts.map(\.id) + v.snippets.map(\.id) + v.forwards.map(\.id)).max() ?? 0
            v.nextId = max(v.nextId, maxId)
            v.safety = vault.safety // this device's own choices stay
            summary = tr("Ersetzt: \(v.hosts.count) Hosts, \(v.snippets.count) Snippets", "Replaced: \(v.hosts.count) hosts, \(v.snippets.count) snippets")
            vault = v
        } else {
            var ids: [UInt64: UInt64] = [:]
            var hosts = 0, snippets = 0, rules = 0
            for var h in c.vault.hosts {
                if let same = vault.hosts.first(where: { ImportPlan.same($0, h) }) {
                    ids[h.id] = same.id
                } else {
                    let id = vault.newId()
                    ids[h.id] = id
                    h.id = id
                    vault.hosts.append(h)
                    hosts += 1
                }
            }
            for var s in c.vault.snippets where !vault.snippets.contains(where: { $0.name == s.name && $0.command == s.command }) {
                s.id = vault.newId()
                vault.snippets.append(s)
                snippets += 1
            }
            for var f in c.vault.forwards where !vault.forwards.contains(where: { $0.label == f.label && $0.bindPort == f.bindPort }) {
                f.id = vault.newId()
                f.hostId = ids[f.hostId] ?? 0
                vault.forwards.append(f)
                rules += 1
            }
            summary = tr("Neu: \(hosts) Hosts, \(snippets) Snippets, \(rules) Regeln", "New: \(hosts) hosts, \(snippets) snippets, \(rules) rules")
        }
        save()
        return summary + tr(", \(keysAdded) Schlüssel, \(configAdded) Einträge in der SSH-Konfiguration, \(knownAdded) bekannte Server.", ", \(keysAdded) keys, \(configAdded) entries in the SSH configuration, \(knownAdded) known servers.")
    }
}
