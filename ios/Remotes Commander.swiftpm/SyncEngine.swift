import Foundation
import SwiftUI
import Security
#if canImport(UIKit)
import UIKit
#endif

// Shared storage point: the Remotes! Commander sync server (Docker on the Docker host,
// port 8797, at home or over the host's own Tailscale). No cloud folder (OneDrive …).
// The same file and the same rules as the Windows/Mac app (see EXPORT-FORMAT.md):
// the device keeps its own copy, merges three ways with the last synced state
// ("base"), and shares changes as soon as the server can be reached.

/// Pause before the next try after a failure, the same as in the Windows app: (1 − 0.5·random) · min(20 s, 1 s · 2^(attempt+1)); back to 0 after a success.
func syncRetryNanoseconds(_ attempt: Int) -> UInt64 {
    let cap = min(20_000.0, 1_000.0 * pow(2.0, Double(min(attempt, 30) + 1)))
    let ms = ((1.0 - 0.5 * Double.random(in: 0...1)) * cap).rounded(.down)
    return UInt64(ms) * 1_000_000
}

/// The Remotes! Commander sync server on the Docker host (port 8797) – the same default as
/// the Windows/Mac app.
let defaultSyncServer = "https://sync.example.com"

/// Settings of the sync on this device (secrets are in the keychain).
struct SyncConfig: Codable, Equatable {
    var enabled = false
    var server = defaultSyncServer
    var deviceId = ""
    var deviceName = ""
    var includeKeys = true

    init() {}

    private enum CodingKeys: String, CodingKey {
        case enabled, mode, server, deviceId, deviceName, includeKeys
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? false
        server = try c.decodeIfPresent(String.self, forKey: .server) ?? defaultSyncServer
        deviceId = try c.decodeIfPresent(String.self, forKey: .deviceId) ?? ""
        deviceName = try c.decodeIfPresent(String.self, forKey: .deviceName) ?? ""
        includeKeys = try c.decodeIfPresent(Bool.self, forKey: .includeKeys) ?? true
        // An older setup with a shared folder has to be set up again with the server;
        // the old Tailscale name of the server is replaced too.
        if (try c.decodeIfPresent(String.self, forKey: .mode)) == "folder" {
            enabled = false
        }
        if (try c.decodeIfPresent(String.self, forKey: .mode)) == "folder" || server.contains("ssh-commander:8787") {
            server = defaultSyncServer
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(enabled, forKey: .enabled)
        try c.encode("server", forKey: .mode)
        try c.encode(server, forKey: .server)
        try c.encode(deviceId, forKey: .deviceId)
        try c.encode(deviceName, forKey: .deviceName)
        try c.encode(includeKeys, forKey: .includeKeys)
    }
}

private enum Secret {
    static let service = "SSHCommander.sync"

    static func get(_ account: String) -> String? {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }

    static func set(_ account: String, _ value: String?) {
        let base: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(base as CFDictionary)
        guard let value else { return }
        var item = base
        item[kSecValueData as String] = Data(value.utf8)
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(item as CFDictionary, nil)
    }
}

@MainActor
final class SyncEngine: ObservableObject {
    @Published private(set) var config = SyncConfig()
    @Published private(set) var status = ""
    @Published private(set) var isError = false
    @Published private(set) var offline = false
    @Published private(set) var running = false
    @Published private(set) var devices: [SyncDevice] = []
    @Published private(set) var revision: UInt64 = 0
    @Published private(set) var lastSync: UInt64 = 0
    /// Fields two devices changed differently, newest first (kept in sync_conflicts.json).
    @Published private(set) var conflicts: [SyncConflict] = []

    private weak var app: AppState?
    private var token: String?
    /// For "Adresse ändern" when the key stays (it is never shown).
    var currentToken: String { token ?? "" }
    private var password: String?
    private var base: Snapshot?
    private var keyCache: (salt: Data, rounds: Int, key: Data)?
    private var pushTask: Task<Void, Never>?
    private var watchTask: Task<Void, Never>?
    private var retryTask: Task<Void, Never>?
    private var again = false
    /// Failed tries in a row (for the growing pause).
    private var retries = 0

    private let folder: URL

    init(app: AppState) {
        self.app = app
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        folder = support.appendingPathComponent("SSH Commander", isDirectory: true)
        var wasFolder = false
        if let d = UserDefaults.standard.data(forKey: "sshc.sync") {
            wasFolder = String(decoding: d, as: UTF8.self).contains("\"folder\"")
            if let c = try? JSONDecoder().decode(SyncConfig.self, from: d) { config = c }
        }
        if config.deviceName.isEmpty { config.deviceName = UIDeviceName.current }
        readFiles()
        app.onLocalChange = { [weak self] in self?.localChanged() }
        #if targetEnvironment(simulator)
        // "--vorschau-abgleich-konflikte": the list of differently changed fields as it
        // looks, with made-up entries. Nothing is saved, nothing is sent.
        if CommandLine.arguments.contains("--vorschau-abgleich-konflikte") {
            config.enabled = true
            token = nil
            password = nil
            status = tr("Auf dem neuesten Stand", "Up to date")
            let t = UInt64(Date().timeIntervalSince1970)
            devices = [
                SyncDevice(id: config.deviceId, name: "iPad", platform: "ios", lastSeen: t - 30),
                SyncDevice(id: "vorschau", name: tr("Büro-PC", "Office PC"), platform: "windows", lastSeen: t - 86400),
            ]
            conflicts = [
                SyncConflict(time: t - 90, what: "host", title: "pve", field: "group", kept: "Server", dropped: "Labor"),
                SyncConflict(time: t - 90, what: "host", title: "pve", field: "password"),
                SyncConflict(time: t - 7200, what: "workspace", title: tr("Server 1 · Proxmox", "Server 1 · Proxmox"), field: "left"),
                SyncConflict(time: t - 86400, what: "host", title: "iMac", field: "address2", kept: "imac.tailnet.example", dropped: ""),
            ]
            return
        }
        #endif
        // Started while the device is locked: the host list can't be read, so there is
        // nothing to compare the server's state with.
        guard !app.unreadable else {
            app.onReadable = { [weak self] in
                self?.readFiles()
                self?.begin(wasFolder: wasFolder)
            }
            return
        }
        begin(wasFolder: wasFolder)
    }

    private func readFiles() {
        if let d = try? app?.store.read(.syncBase) { base = try? JSONDecoder.snake.decode(Snapshot.self, from: d) }
        if let d = try? Data(contentsOf: conflictsURL) { conflicts = (try? JSONDecoder().decode([SyncConflict].self, from: d)) ?? [] }
        if config.enabled {
            token = Secret.get("token")
            password = Secret.get("password")
        }
    }

    private func begin(wasFolder: Bool) {
        if config.enabled && token != nil && password != nil {
            syncNow()
            startWatching()
        } else if config.enabled {
            status = tr("Bitte Zugangsschlüssel und Passwort erneut eingeben.", "Please enter the access key and password again.")
            isError = true
        } else if wasFolder {
            status = tr("Der Abgleich läuft jetzt nur noch über den Sync-Server – bitte einmal neu verbinden.", "Syncing now only runs through the sync server – please connect once again.")
            isError = true
        }
    }

    private var conflictsURL: URL { folder.appendingPathComponent("sync_conflicts.json") }

    /// How many differently changed fields are kept for looking at.
    private static let conflictsKept = 30

    private func note(_ new: [SyncConflict]) {
        guard !new.isEmpty else { return }
        conflicts = Array((new + conflicts).prefix(Self.conflictsKept))
        saveConflicts()
    }

    func clearConflicts() {
        conflicts = []
        saveConflicts()
    }

    private func saveConflicts() {
        if conflicts.isEmpty {
            try? FileManager.default.removeItem(at: conflictsURL)
        } else if let d = try? JSONEncoder().encode(conflicts) {
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? d.write(to: conflictsURL, options: [.atomic, .completeFileProtection])
        }
    }

    private func saveConfig() {
        if let d = try? JSONEncoder().encode(config) { UserDefaults.standard.set(d, forKey: "sshc.sync") }
    }

    private func saveBase() {
        if let b = base, let d = try? JSONEncoder.snake.encode(b) {
            try? app?.store.write(.syncBase, d)
        } else {
            app?.store.drop(.syncBase)
        }
    }

    /// Takes a device off the server's list (an old PC, a sold phone). One still in use
    /// registers again with its next sync.
    func removeDevice(_ id: String) {
        Task {
            guard let r = try? await call("DELETE", "/api/v1/devices/\(id)"),
                  let list = r.json["devices"] as? [[String: Any]] else { return }
            devices = list.map {
                SyncDevice(id: $0["id"] as? String ?? "", name: $0["name"] as? String ?? "",
                           platform: $0["platform"] as? String ?? "",
                           lastSeen: ($0["last_seen"] as? NSNumber)?.uint64Value ?? 0)
            }.sorted { $0.lastSeen > $1.lastSeen }
        }
    }

    // MARK: Server calls

    private func call(_ method: String, _ path: String, body: [String: Any]? = nil, timeout: TimeInterval = 15) async throws -> MiniHTTP.Reply {
        let data = try body.map { try JSONSerialization.data(withJSONObject: $0) }
        return try await MiniHTTP.request(method, base: config.server, path: path, token: token ?? "", body: data, timeout: timeout)
    }

    /// Ok(true) when data is stored on the server already.
    static func probe(server: String, token: String) async throws -> Bool {
        let h = try await MiniHTTP.request("GET", base: server, path: "/health", token: token)
        guard h.status == 200, h.json["name"] as? String == "SSH Commander Sync" else {
            throw MiniHTTP.Failure.badURL(tr("Unter dieser Adresse läuft kein Sync-Server von Remotes! Commander.", "No Remotes! Commander sync server is running at this address."))
        }
        let s = try await MiniHTTP.request("GET", base: server, path: "/api/v1/state", token: token)
        guard s.status == 200 else { throw MiniHTTP.Failure.badURL(MiniHTTP.explain(s)) }
        return ((s.json["revision"] as? NSNumber)?.uint64Value ?? 0) > 0
    }

    private func key(for sealed: SealedFile?) async throws -> (Data, Data, Int) {
        if let c = keyCache, sealed == nil || (c.salt == sealed!.salt && c.rounds == sealed!.rounds) {
            return (c.key, c.salt, c.rounds)
        }
        let salt = sealed?.salt ?? Backup.randomBytes(16)
        let rounds = sealed?.rounds ?? Backup.rounds
        let pw = password ?? ""
        // The slow password step runs once, off the main thread.
        guard let key = await Task.detached(operation: { Backup.pbkdf2(pw, salt: salt, rounds: rounds) }).value else {
            throw BackupError.failed
        }
        keyCache = (salt, rounds, key)
        return (key, salt, rounds)
    }

    // MARK: Registering and syncing

    func register(server: String, token: String, password: String, deviceName: String, includeKeys: Bool) async -> String? {
        var c = config
        c.server = server.trimmingCharacters(in: .whitespaces)
        c.deviceName = deviceName.trimmingCharacters(in: .whitespaces)
        c.includeKeys = includeKeys
        if c.deviceId.isEmpty {
            c.deviceId = Backup.randomBytes(8).map { String(format: "%02x", $0) }.joined()
        }
        config = c
        self.token = token.trimmingCharacters(in: .whitespaces)
        self.password = password
        base = nil
        keyCache = nil
        if let error = await runOnce() {
            self.password = nil
            return error
        }
        config.enabled = true
        saveConfig()
        Secret.set("token", self.token)
        Secret.set("password", password)
        startWatching()
        return nil
    }

    /// A registered device is given another address or key for its server (the move to
    /// https, a renewed key). Taken only if that is the same shared place: a sync server
    /// of this app that accepts the key and whose data opens with this device's sync
    /// password. Returns the reason if not; nothing is changed then.
    func changeAccess(server: String, token: String) async -> String? {
        let server = server.trimmingCharacters(in: .whitespaces)
        let token = token.trimmingCharacters(in: .whitespaces)
        do {
            let h = try await MiniHTTP.request("GET", base: server, path: "/health", token: token)
            guard h.status == 200, h.json["name"] as? String == "SSH Commander Sync" else {
                return tr("Unter dieser Adresse läuft kein Sync-Server von Remotes! Commander.", "No Remotes! Commander sync server is running at this address.")
            }
            let g = try await MiniHTTP.request("GET", base: server, path: "/api/v1/vault", token: token)
            var stored: Data?
            if g.status == 200 {
                stored = (g.json["data"] as? String).map { Data($0.utf8) }
            } else if !(g.status == 404 && g.json["revision"] != nil) {
                return MiniHTTP.explain(g)
            }
            let pw = password
            let opens: Bool? = await Task.detached { () -> Bool? in
                guard let stored, let pw else { return nil }
                guard let sealed = try? Backup.unpack(stored),
                      let key = Backup.pbkdf2(pw, salt: sealed.salt, rounds: sealed.rounds) else { return false }
                return (try? Backup.open(sealed, key: key)) != nil
            }.value
            if let why = SyncAccess.refusal(hasData: stored != nil, opens: opens, syncedBefore: base != nil) {
                return why
            }
        } catch {
            return error.localizedDescription
        }
        watchTask?.cancel()
        retryTask?.cancel()
        config.server = server
        saveConfig()
        self.token = token
        Secret.set("token", token)
        retries = 0
        syncNow()
        startWatching()
        return nil
    }

    func disconnect() {
        watchTask?.cancel()
        retryTask?.cancel()
        pushTask?.cancel()
        config.enabled = false
        saveConfig()
        Secret.set("token", nil)
        Secret.set("password", nil)
        token = nil
        password = nil
        base = nil
        saveBase()
        clearConflicts()
        devices = []
        status = ""
        isError = false
        offline = false
    }

    func setIncludeKeys(_ on: Bool) {
        config.includeKeys = on
        saveConfig()
        syncNow()
    }

    /// A short pause after typing, then share (as the Windows app: 1.5 s).
    func localChanged() {
        guard config.enabled else { return }
        pushTask?.cancel()
        pushTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            if !Task.isCancelled { self?.syncNow() }
        }
    }

    func syncNow() {
        guard config.enabled else { return }
        if running {
            again = true
            return
        }
        Task { [weak self] in
            guard let self else { return }
            _ = await self.runOnce()
            if self.again {
                self.again = false
                self.syncNow()
            }
        }
    }

    /// Waits on the server for news from other devices (up to 25 s per request).
    private func startWatching() {
        watchTask?.cancel()
        watchTask = Task { [weak self] in
            var fails = 0
            while !Task.isCancelled {
                guard let self, self.config.enabled else { return }
                let since = self.revision
                // While offline only a short question: the notice goes as soon as the server
                // answers, not when its 25 s are over.
                let wait = self.offline || fails > 0 ? 1 : 25
                do {
                    let r = try await self.call("GET", "/api/v1/wait?since=\(since)&timeout=\(wait)", timeout: TimeInterval(wait))
                    let rev = (r.json["revision"] as? NSNumber)?.uint64Value ?? since
                    if r.status == 200 {
                        fails = 0
                        if rev != since || self.offline { self.syncNow() }
                    } else {
                        try? await Task.sleep(nanoseconds: syncRetryNanoseconds(fails))
                        fails += 1
                    }
                } catch {
                    if Task.isCancelled { return }
                    // One broken request says nothing: iOS cuts the waiting one when the app
                    // goes into the background. Only the second failure in a row is "offline".
                    if fails > 0, !self.offline {
                        self.offline = true
                        self.status = tr("Offline – Änderungen bleiben auf diesem Gerät und werden nachgereicht.", "Offline – changes stay on this device and are sent later.")
                        self.isError = true
                    }
                    try? await Task.sleep(nanoseconds: syncRetryNanoseconds(fails))
                    fails += 1
                }
            }
        }
    }

    /// This app's version as the server lists it, e.g. "2.2.4 (19)" – it said "1.4" for
    /// every build until 25.11.2026.
    static var appVersion: String {
        let info = Bundle.main.infoDictionary ?? [:]
        let short = info["CFBundleShortVersionString"] as? String ?? "?"
        guard let build = info["CFBundleVersion"] as? String, !build.isEmpty, build != short else { return short }
        return "\(short) (\(build))"
    }

    /// One round: register, read, merge, write. Returns an error text or nil.
    @discardableResult
    private func runOnce() async -> String? {
        guard let app, !app.unreadable, password != nil, token != nil else { return tr("Nicht verbunden.", "Not connected.") }
        running = true
        defer { running = false }
        let startLocal = Snapshot(app.vault)
        do {
            let me = SyncDevice(id: config.deviceId, name: config.deviceName, platform: "ios", lastSeen: now())
            let reg = try await call("POST", "/api/v1/devices", body: [
                "id": me.id, "name": me.name, "platform": "ios", "app_version": Self.appVersion,
            ])
            if reg.status != 200 { throw MiniHTTP.Failure.badURL(MiniHTTP.explain(reg)) }
            if let list = reg.json["devices"] as? [[String: Any]] {
                devices = list.map {
                    SyncDevice(id: $0["id"] as? String ?? "", name: $0["name"] as? String ?? "",
                               platform: $0["platform"] as? String ?? "",
                               lastSeen: ($0["last_seen"] as? NSNumber)?.uint64Value ?? 0)
                }.sorted { $0.lastSeen > $1.lastSeen }
            }

            for _ in 0..<4 {
                var remote: BackupContents?
                var sealed: SealedFile?
                var rev: UInt64 = 0
                var fileData: Data?
                let g = try await call("GET", "/api/v1/vault")
                if g.status == 200 {
                    rev = (g.json["revision"] as? NSNumber)?.uint64Value ?? 0
                    fileData = (g.json["data"] as? String).map { Data($0.utf8) }
                } else if g.status != 404 {
                    throw MiniHTTP.Failure.badURL(MiniHTTP.explain(g))
                }
                if let fileData {
                    let s = try Backup.unpack(fileData)
                    let (k, _, _) = try await key(for: s)
                    remote = try Backup.open(s, key: k)
                    sealed = s
                }

                // Written by an older app: it dropped the fields only version 2 knows; they
                // are taken from this device's copy instead of being read as deleted.
                let remoteSnap = remote.map { r -> Snapshot in
                    var snap = Snapshot(r.vault)
                    if r.vault.schema < 2 {
                        for i in snap.hosts.indices where !snap.hosts[i].hasV2Fields {
                            if let mine = startLocal.hosts.first(where: { $0.id == snap.hosts[i].id }) {
                                snap.hosts[i].takeV2Fields(from: mine)
                            }
                        }
                    }
                    if r.vault.schema < 3 {
                        for i in snap.hosts.indices where !snap.hosts[i].hasV3Fields {
                            if let mine = startLocal.hosts.first(where: { $0.id == snap.hosts[i].id }) {
                                snap.hosts[i].takeV3Fields(from: mine)
                            }
                        }
                    }
                    if r.vault.schema < 6 {
                        // It doesn't know workspaces: they are as they were.
                        snap.workspaces = base.map { $0.workspaces } ?? startLocal.workspaces
                        for i in snap.hosts.indices where !snap.hosts[i].hasV6Fields {
                            if let mine = startLocal.hosts.first(where: { $0.id == snap.hosts[i].id }) {
                                snap.hosts[i].takeV6Fields(from: mine)
                            }
                        }
                    }
                    if r.vault.schema < 7 {
                        // It doesn't know the TeamViewer session link: that is as it was.
                        for i in snap.hosts.indices where !snap.hosts[i].hasV7Fields {
                            if let mine = startLocal.hosts.first(where: { $0.id == snap.hosts[i].id }) {
                                snap.hosts[i].takeV7Fields(from: mine)
                            }
                        }
                    }
                    // It doesn't know the numbers of the web pages: they stay as they are here.
                    if r.vault.schema < 9 {
                        snap.keepV9Fields(from: startLocal)
                    }
                    if r.vault.schema < 10 {
                        for i in snap.hosts.indices where !snap.hosts[i].hasV10Fields {
                            if let mine = startLocal.hosts.first(where: { $0.id == snap.hosts[i].id }) {
                                snap.hosts[i].takeV10Fields(from: mine)
                            }
                        }
                    }
                    if r.vault.schema < 11 {
                        snap.keepV11Fields(from: startLocal)
                    }
                    // Older writers don't carry the RustDesk server: it isn't gone.
                    if r.vault.schema < 4 {
                        snap.rustdeskServer = base?.rustdeskServer ?? startLocal.rustdeskServer
                    }
                    return snap
                }
                let first = remoteSnap.map { SyncMerge.mergeAll(base: base, local: startLocal, remote: $0) }
                let merged = first?.snapshot ?? startLocal

                let marks = merged.keyMarks ?? []
                var keys = remote?.keys ?? []
                if config.includeKeys {
                    // An earlier build shared every key of this device: written down as it was.
                    KeyShare.migrate(all: app.keys.map(\.fingerprint))
                    for k in app.keys where KeyShare.contains(k.fingerprint) && !keys.contains(where: { $0.name == k.name }) {
                        keys.append(KeyFile(name: k.name, privateKey: k.privateKey, publicKey: k.publicKey))
                    }
                }
                // A retired key and one that belongs to a single device leave the shared
                // keys – every time, whoever put them there again.
                keys.removeAll { KeyMarks.keptBack(marks, name: $0.name, publicKey: $0.publicKey) }
                let remoteCfg = remote?.sshConfig
                let remoteKnown = remote?.knownHosts
                let localCfg = app.sshConfig.isEmpty ? nil : app.sshConfig
                let localKnown = app.knownHosts.isEmpty ? nil : app.knownHosts
                let cfg: String? = {
                    switch (remoteCfg, localCfg) {
                    case let (r?, l?): return SSHConfig.merge(existing: r, incoming: l).0
                    case let (r, l): return r ?? l
                    }
                }()
                let known: String? = {
                    switch (remoteKnown, localKnown) {
                    case let (r?, l?): return KnownHosts.mergeLines(existing: r, incoming: l).0
                    case let (r, l): return r ?? l
                    }
                }()

                var info = remote?.sync ?? SyncInfo()
                let t = now()
                let meStale = info.devices.first(where: { $0.id == me.id }).map { t > $0.lastSeen + 600 || $0.name != me.name } ?? true
                let changed = remote == nil || merged != remoteSnap || keys.map(\.name).sorted() != (remote?.keys ?? []).map(\.name).sorted()
                    || cfg != remoteCfg || known != remoteKnown || meStale

                if changed {
                    info.devices.removeAll { $0.id == me.id }
                    info.devices.append(SyncDevice(id: me.id, name: me.name, platform: "ios", lastSeen: t))
                    info.devices.sort { $0.lastSeen > $1.lastSeen }
                    info.revision += 1
                    info.writer = me.id
                    var vault = app.vault
                    vault.schema = Vault.currentSchema
                    vault.safety = Safety() // each device has its own
                    merged.apply(to: &vault)
                    var contents = BackupContents()
                    contents.created = t
                    contents.vault = vault
                    contents.keys = keys
                    contents.sshConfig = cfg
                    contents.knownHosts = known
                    contents.sync = info
                    let (k, salt, rounds) = try await key(for: sealed)
                    let file = try Backup.seal(contents, key: k, salt: salt, rounds: rounds)
                    let put = try await call("PUT", "/api/v1/vault", body: [
                        "base_revision": rev, "device_id": me.id, "data": String(decoding: file, as: UTF8.self),
                    ])
                    if put.status == 409 { continue } // someone else wrote meanwhile: start over
                    guard put.status == 200 else { throw MiniHTTP.Failure.badURL(MiniHTTP.explain(put)) }
                    rev = (put.json["revision"] as? NSNumber)?.uint64Value ?? rev + 1
                }

                // Bring the result in; edits made meanwhile are laid over it.
                let nowLocal = Snapshot(app.vault)
                var moves = first?.moves ?? [:]
                var differing = first?.conflicts ?? []
                let result: Snapshot
                if nowLocal == startLocal {
                    result = merged
                } else {
                    // With the hosts under the ids this round gave them.
                    var mine = nowLocal
                    mine.moveHosts(moves)
                    var was = startLocal
                    was.moveHosts(moves)
                    let over = SyncMerge.mergeAll(base: was, local: mine, remote: merged)
                    moves.merge(over.moves) { _, new in new }
                    differing += over.conflicts
                    result = over.snapshot
                }
                if result != nowLocal {
                    result.apply(to: &app.vault)
                }
                app.followHostMoves(moves)
                note(differing)
                if nowLocal != startLocal { again = true }
                // First what the marks say goes, then what is shared comes in.
                app.followKeyMarks(device: me.id)
                app.importKeys(keys)
                KeyShare.note(keys.map { KeyMarks.fingerprint($0.publicKey) })
                if let cfg { app.sshConfig = cfg }
                if let known { app.knownHosts = known }
                base = merged
                // The shared state is remembered on disk only when the hosts are there: with
                // old hosts beside a new shared state, the next start would take the old
                // values for a change made here and overwrite the other devices'.
                if app.saveQuietly() { saveBase() }
                revision = rev
                lastSync = t
                offline = false
                isError = false
                status = changed ? tr("Änderungen geteilt", "Changes shared") : tr("Auf dem neuesten Stand", "Up to date")
                retryTask?.cancel()
                retries = 0
                return nil
            }
            throw MiniHTTP.Failure.badURL(tr("Andere Geräte schreiben gerade – es wird gleich noch einmal versucht.", "Other devices are writing right now – trying again shortly."))
        } catch {
            let text = error.localizedDescription
            // By the kind of failure, not by its words – those depend on the language.
            let unreachable = (error as? MiniHTTP.Failure)?.isOffline ?? false
            // The first failure is tried again quietly, see `startWatching`.
            if !unreachable || offline || retries > 0 {
                offline = unreachable
                isError = true
                status = unreachable ? tr("Offline – Änderungen bleiben auf diesem Gerät und werden nachgereicht.", "Offline – changes stay on this device and are sent later.") : text
            }
            if config.enabled {
                retryTask?.cancel()
                let pause = syncRetryNanoseconds(retries)
                retries += 1
                retryTask = Task { [weak self] in
                    try? await Task.sleep(nanoseconds: pause)
                    if !Task.isCancelled { self?.syncNow() }
                }
            }
            return text
        }
    }
}

/// The device's name for the list of registered devices.
enum UIDeviceName {
    static var current: String {
        #if canImport(UIKit)
        return UIDevice.current.name
        #else
        return "iPad/iPhone"
        #endif
    }
}
