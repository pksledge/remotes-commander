import SwiftUI
import UIKit
import QuickLook
import UniformTypeIdentifiers
// Citadel's types do not yet carry complete Swift 6 Sendable annotations.
@preconcurrency import Citadel

// "Dateien": the files of one SSH host. Signs in with the host's SSH profile –
// same address, user, key or password and the same known-hosts check as the
// terminal – but over a connection of its own, so an open terminal goes on
// working beside it. What talks to the server is in SFTPEngine.swift.
//
// "Dateifreigabe": the same browser on the host's file share (SMB), signed in
// with the share's user and password from the host. What talks to the server
// there is in SMBEngine.swift; the browser itself only knows `RemoteFiles`.

/// What a file browser shows: the host whose files it is, and how they are reached.
struct FilesTarget: Identifiable {
    /// Over the host's SSH profile (SFTP), the host's file share (SMB), or a RustDesk
    /// file session to the peer the RustDesk screen shows (RustDeskFiles.swift).
    enum Kind { case sftp, smb, rustdesk }

    let id = UUID()
    let host: Host
    var kind: Kind = .sftp
    /// For `.rustdesk`: the peer and its server settings.
    var rustdesk: RustDeskTarget? = nil
}

extension Host {
    /// Who signs in to the host's file share: the Windows user and password if
    /// given, otherwise the ones of the SSH profile.
    var shareSignIn: (user: String, password: String) {
        let own = windowsUser.trimmingCharacters(in: .whitespaces)
        let user = own.isEmpty ? username.trimmingCharacters(in: .whitespaces) : own
        let password = !own.isEmpty && !windowsPassword.isEmpty ? windowsPassword : self.password
        return (user, password)
    }

    /// The share as a link ("smb://rechner/freigabe/ordner"), the way the PC and
    /// the Mac show it. `address` is the machine.
    func shareLink(_ address: String) -> String {
        let steps = smbShare.split(whereSeparator: { $0 == "/" || $0 == "\\" })
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        return (["smb://" + address] + steps).joined(separator: "/")
    }
}

/// The state of one file browser: where it is, what is listed, what is on its way.
@MainActor
final class FileBrowser: ObservableObject {
    enum Phase: Equatable {
        case needsPassword
        case connecting
        case ready
        case failed(String)
    }

    /// A file on its way.
    struct Transfer: Equatable {
        var name: String
        var upload: Bool
        var done: UInt64 = 0
        var total: UInt64?
        /// "2 von 5" when several files were picked.
        var number = 1
        var count = 1
        var stopping = false

        var fraction: Double? {
            guard let total, total > 0 else { return nil }
            return min(1, Double(done) / Double(total))
        }
    }

    /// What a fetched file is for.
    enum Use { case preview, save, share }

    /// A fetched file the "Sichern" picker or the share sheet is shown for.
    struct Handout: Identifiable {
        let id = UUID()
        let url: URL
    }

    /// Asked when an upload meets a name that is taken.
    struct Conflict: Identifiable {
        let id = UUID()
        let name: String
        /// More files follow: skipping this one is an answer of its own.
        let more: Bool
        /// A folder of that name is there: "replace" then means putting the files into it.
        var folder = false
    }

    enum Answer { case replace, keepBoth, skip, stop }

    private struct NeedsPassword: Error {}

    let host: Host
    let kind: FilesTarget.Kind
    /// For `.rustdesk`: the peer and its server settings.
    let rustdesk: RustDeskTarget?

    @Published private(set) var phase: Phase = .connecting
    @Published private(set) var address = ""
    @Published private(set) var path = "/"
    @Published private(set) var entries: [RemoteEntry] = []
    @Published private(set) var loading = false
    /// The folder shown could not be read again.
    @Published private(set) var listError: String?
    @Published var notice: String?
    @Published private(set) var transfer: Transfer?
    @Published private(set) var conflict: Conflict?
    @Published var preview: URL?
    @Published var saving: Handout?
    @Published var sharing: Handout?

    private weak var app: AppState?
    private var connection: (any RemoteFiles)?
    private var connecting: Task<any RemoteFiles, Error>?
    /// The password typed for this browser, kept in memory so signing in again
    /// doesn't have to ask. Never saved.
    private var typedPassword: String?
    private var started = false
    private var closed = false
    /// Counts listings: the answer to an earlier one must not replace a later one.
    private var generation = 0
    private var job: Task<Void, Never>?
    private var jobNumber = 0
    private var waiting: CheckedContinuation<Answer, Never>?
    private var answered = Date.distantPast
    /// Files fetched in this browser, so "Vorschau" and then "Teilen" fetch once.
    private var fetched: [String: URL] = [:]
    private let scratch: URL
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid

    private static var scratchBase: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("rc-dateien", isDirectory: true)
    }

    init(host: Host, kind: FilesTarget.Kind = .sftp, rustdesk: RustDeskTarget? = nil) {
        self.host = host
        self.kind = kind
        self.rustdesk = rustdesk
        scratch = Self.scratchBase.appendingPathComponent(UUID().uuidString, isDirectory: true)
    }

    var busy: Bool { job != nil }

    /// The list of a server's shares: nothing can be put there or changed.
    var atShareList: Bool { kind == .smb && path == "/" }

    /// What the errors of this kind of connection mean.
    private var engine: any RemoteFiles.Type {
        switch kind {
        case .sftp: return SFTPConnection.self
        case .smb: return SMBConnection.self
        case .rustdesk: return RustDeskFiles.self
        }
    }

    private var target: (host: String, port: Int, user: String, key: StoredKey?) {
        TerminalSession.target(for: host, app: app)
    }

    /// Where the host's file share is: the machine behind the host's address,
    /// looked up in the ssh config the way the VNC screen does it.
    private var machine: String {
        let typed = host.address.trimmingCharacters(in: .whitespaces)
        return SSHConfig.resolve(typed, in: app?.sshConfig ?? "").hostName ?? typed
    }

    /// Whether there is something to sign in with, or the screen has to ask first.
    private var canSignIn: Bool {
        if typedPassword != nil { return true }
        switch kind {
        case .sftp: return target.key != nil || !host.password.isEmpty
        // Without a user the share is tried as a guest: no password to ask for.
        case .smb: return !host.shareSignIn.password.isEmpty || host.shareSignIn.user.isEmpty
        case .rustdesk: return !(rustdesk?.password.isEmpty ?? true)
        }
    }

    // MARK: Connecting

    func start(app: AppState) {
        guard !started else { return }
        started = true
        self.app = app
        switch kind {
        case .sftp:
            let t = target
            address = "\(t.user)@\(t.host)" + (t.port == 22 ? "" : ":\(t.port)")
            app.noteConnection(host, target: host.subtitle, kind: "Dateien")
        case .smb:
            let user = host.shareSignIn.user
            address = (user.isEmpty ? "Gast" : user) + "@" + machine
            app.noteConnection(host, target: host.shareLink(machine), kind: "Dateifreigabe")
        case .rustdesk:
            let peer = rustdesk?.peer ?? host.rustdeskId
            address = "RustDesk " + peer
            app.noteConnection(host, target: "RustDesk " + peer, kind: "Dateien über RustDesk")
        }
        Self.removeLeftovers()
        connect()
    }

    /// Signs in (again) and shows the home folder – or the folder shown before.
    /// Without a key and without a stored password the screen asks first.
    func connect(password: String? = nil) {
        if let password { typedPassword = password }
        guard !closed else { return }
        if !canSignIn {
            phase = .needsPassword
            return
        }
        let back = phase == .ready || !entries.isEmpty ? path : nil
        phase = .connecting
        let old = connection
        connection = nil
        Task {
            await old?.close()
            do {
                let c = try await live()
                let first: String
                if let back { first = back } else { first = try await c.home() }
                await load(first)
            } catch {
                failed(error, going: nil)
            }
        }
    }

    /// The connection, signing in if there is none (any more).
    private func live() async throws -> any RemoteFiles {
        if closed { throw RemoteFailure.closed }
        if let c = connection, await c.isConnected { return c }
        if let connecting { return try await connecting.value }
        let task: Task<any RemoteFiles, Error>
        switch kind {
        case .sftp: task = try signInSFTP()
        case .smb: task = try signInSMB()
        case .rustdesk: task = try signInRustDesk()
        }
        connecting = task
        do {
            let c = try await task.value
            connecting = nil
            if closed {
                await c.close()
                throw RemoteFailure.closed
            }
            connection = c
            return c
        } catch {
            connecting = nil
            throw error
        }
    }

    /// Signing in over the host's SSH profile.
    private func signInSFTP() throws -> Task<any RemoteFiles, Error> {
        let t = target
        let password = typedPassword ?? (host.password.isEmpty ? nil : host.password)
        guard t.key != nil || password != nil else { throw NeedsPassword() }
        let pattern = KnownHosts.pattern(host: t.host, port: t.port)
        let known = app?.knownHosts ?? ""
        // Lives as long as the connection, so it must not keep the browser alive.
        let learned: @Sendable (String) -> Void = { [weak self] line in
            guard let self else { return }
            Task { @MainActor in self.learn(line) }
        }
        return Task { () async throws -> any RemoteFiles in
            let auth = try TerminalSession.authMethod(user: t.user, key: t.key, password: password)
            // The same check as the terminal's: known → go on, new → remember, changed → refuse.
            let check = HostKeyCheck(pattern: pattern, known: known, onNew: learned)
            return try await SFTPConnection.connect(host: t.host, port: t.port, auth: auth, hostKey: .custom(check))
        }
    }

    /// Signing in to the host's file share. The password is the stored one or
    /// the one typed for this browser; it goes nowhere but to the server.
    private func signInSMB() throws -> Task<any RemoteFiles, Error> {
        guard canSignIn else { throw NeedsPassword() }
        let machine = self.machine
        guard !machine.isEmpty else {
            throw RemoteFailure.local("Für die Dateifreigabe fehlt die Adresse am Host.")
        }
        let who = host.shareSignIn
        #if targetEnvironment(simulator)
        // The simulator preview's throwaway server listens on a port of its own.
        var login = SMBLogin(host: machine, user: who.user, password: typedPassword ?? who.password)
        if let p = AppState.previewSharePort { login.port = p }
        #else
        let login = SMBLogin(host: machine, user: who.user, password: typedPassword ?? who.password)
        #endif
        let share = host.smbShare
        return Task { () async throws -> any RemoteFiles in
            try await SMBConnection.connect(login, start: share)
        }
    }

    /// A file session to the RustDesk peer, with the stored RustDesk password or the
    /// one typed for this browser.
    private func signInRustDesk() throws -> Task<any RemoteFiles, Error> {
        guard let t = rustdesk else { throw RemoteFailure.local("Für die Dateien über RustDesk fehlt die Gegenstelle.") }
        let password = typedPassword ?? t.password
        guard !password.isEmpty else { throw NeedsPassword() }
        let (rendezvous, relay, key) = (t.server["custom-rendezvous-server"] ?? "", t.server["relay-server"] ?? "", t.server["key"] ?? "")
        let (peer, name) = (t.peer, UIDevice.current.name)
        return Task { () async throws -> any RemoteFiles in
            try await RustDeskFiles.connect(rendezvous: rendezvous, relay: relay, key: key, peer: peer, password: password, name: name)
        }
    }

    private func learn(_ line: String) {
        // A terminal opened at the same moment may have learned it already.
        guard let app, !app.knownHosts.contains(line) else { return }
        app.learnHostKey(line)
    }

    /// Runs something on the connection. If the connection turns out to be gone
    /// (the app was away, the network changed), once more on a fresh one.
    private func run<T: Sendable>(_ work: @escaping @Sendable (any RemoteFiles) async throws -> T) async throws -> T {
        let c = try await live()
        do {
            return try await work(c)
        } catch {
            guard engine.isConnectionLoss(error), !closed else { throw error }
            if connection === c { connection = nil }
            await c.close()
            return try await work(try await live())
        }
    }

    private func explain(_ error: Error) -> String {
        engine.explain(error) ?? TerminalSession.explain(error)
    }

    /// The app is in front again: a connection iOS closed meanwhile is replaced
    /// now, not at the next tap.
    func appBecameActive() {
        guard phase == .ready, job == nil else { return }
        Task {
            if let c = connection, await c.isConnected { return }
            await load(path, quiet: true)
        }
    }

    /// The browser is closed for good: connection, transfers, fetched files.
    func shutdown() {
        guard !closed else { return }
        closed = true
        job?.cancel()
        if waiting != nil { answer(.stop) }
        let c = connection
        connection = nil
        Task { await c?.close() }
        try? FileManager.default.removeItem(at: scratch)
    }

    /// Let go without "Schließen" (the screen behind it was rebuilt): the
    /// connection must not stay open behind the app's back.
    isolated deinit {
        if !closed, let c = connection {
            Task { await c.close() }
        }
        try? FileManager.default.removeItem(at: scratch)
    }

    /// Nothing of this browser is on screen above it – a preview, a picker or
    /// the share sheet would still need the fetched file.
    var nothingShown: Bool { preview == nil && saving == nil && sharing == nil }

    /// Asks iOS for the time it grants an app to finish up (about 30 seconds):
    /// a short look into another app doesn't cost a running transfer.
    private func beginBackgroundTime() {
        guard backgroundTask == .invalid else { return }
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "Dateiübertragung") { [weak self] in
            // Time is up: give the task back, or iOS ends the whole app.
            MainActor.assumeIsolated { self?.endBackgroundTime() }
        }
    }

    private func endBackgroundTime() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    // MARK: Folders

    func open(_ folder: String) {
        Task { await load(folder) }
    }

    func up() {
        open(RemotePath.parent(path))
    }

    func refresh() async {
        await load(path, quiet: true)
    }

    func goHome() {
        Task {
            do {
                let home = try await run { try await $0.home() }
                await load(home)
            } catch {
                failed(error, going: nil)
            }
        }
    }

    /// Opens a typed path: absolute, relative to the folder shown, or with "~" for home.
    func go(to typed: String) {
        var wanted = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !wanted.isEmpty else { return }
        let here = path
        Task {
            do {
                if wanted == "~" || wanted.hasPrefix("~/") {
                    let home = try await run { try await $0.home() }
                    wanted = wanted == "~" ? home : RemotePath.join(home, String(wanted.dropFirst(2)))
                } else if !wanted.hasPrefix("/") {
                    wanted = RemotePath.join(here, wanted)
                }
                let asked = wanted
                let real = try await run { try await $0.resolve(asked) }
                await load(real)
            } catch {
                failed(error, going: wanted)
            }
        }
    }

    private func load(_ wanted: String, quiet: Bool = false) async {
        generation += 1
        let gen = generation
        if !quiet { loading = true }
        do {
            let list = try await run { try await $0.list(wanted) }
            guard gen == generation else { return }
            path = wanted
            entries = list
            listError = nil
            phase = .ready
        } catch {
            guard gen == generation else { return }
            failed(error, going: wanted)
        }
        loading = false
    }

    /// Something about connecting or listing went wrong. Where it is shown
    /// depends on what there is to go back to.
    private func failed(_ error: Error, going wanted: String?) {
        if closed { return }
        if error is NeedsPassword {
            phase = .needsPassword
            return
        }
        var text = explain(error)
        // A typed password that was refused is asked for again, not tried again.
        if engine.isSignInRefused(error) {
            switch kind {
            case .sftp:
                if target.key == nil, host.password.isEmpty { typedPassword = nil }
            case .smb:
                if host.shareSignIn.password.isEmpty { typedPassword = nil }
                if host.shareSignIn.user.isEmpty {
                    text += " Am Host ist kein Benutzer hinterlegt – die App hat es als Gast versucht."
                }
            case .rustdesk:
                if rustdesk?.password.isEmpty ?? true { typedPassword = nil }
            }
        }
        let serverSaidNo = engine.saidNo(error)
        if !serverSaidNo || (phase != .ready && entries.isEmpty && listError == nil) {
            // No connection, or nothing shown yet: the whole screen says so.
            phase = .failed(text)
            return
        }
        // The connection is there, the server just said no: back to the list.
        phase = .ready
        if let wanted, wanted == path {
            // The folder shown itself can no longer be read.
            entries = []
            listError = text
        } else if let wanted {
            // The folder shown stays; the one asked for could not be opened.
            notice = "„\(RemotePath.name(wanted))“ lässt sich nicht öffnen. \(text)"
        } else {
            notice = text
        }
    }

    func makeFolder(_ typed: String) {
        let name = typed.trimmingCharacters(in: .whitespaces)
        guard RemotePath.isValidName(name) else {
            notice = RemoteFailure.badName(name).text
            return
        }
        let new = RemotePath.join(path, name)
        change { try await $0.makeFolder(new) }
    }

    func rename(_ entry: RemoteEntry, to typed: String) {
        let name = typed.trimmingCharacters(in: .whitespaces)
        guard name != entry.name else { return }
        guard RemotePath.isValidName(name) else {
            notice = RemoteFailure.badName(name).text
            return
        }
        let new = RemotePath.join(RemotePath.parent(entry.path), name)
        change { try await $0.rename(entry.path, to: new) }
    }

    func delete(_ entry: RemoteEntry) {
        // A link is removed as what it is, whatever it points to.
        let folder = entry.isDirectory && !entry.isLink
        let engine = self.engine
        change { c in
            do {
                if folder { try await c.removeFolder(entry.path) } else { try await c.removeFile(entry.path) }
            } catch where folder && engine.isFolderNotEmpty(error) {
                throw RemoteFailure.local("Der Ordner „\(entry.name)“ ist nicht leer. Hier lassen sich nur leere Ordner löschen.")
            }
        }
    }

    /// Changes something on the server, then shows the folder as it is now.
    private func change(_ work: @escaping @Sendable (any RemoteFiles) async throws -> Void) {
        Task {
            do {
                try await run(work)
            } catch {
                if !closed { notice = explain(error) }
            }
            await load(path, quiet: true)
        }
    }

    // MARK: Fetching

    /// Fetches a file into a temporary file, then shows it, hands it to the
    /// "Sichern" picker or to the share sheet.
    func fetch(_ entry: RemoteEntry, for use: Use) {
        guard !entry.isDirectory else { return }
        let key = "\(entry.path)|\(entry.size ?? 0)|\(entry.modified?.timeIntervalSince1970 ?? 0)"
        if let url = fetched[key], FileManager.default.fileExists(atPath: url.path) {
            hand(url, for: use)
            return
        }
        guard job == nil else {
            notice = "Es läuft bereits eine Übertragung."
            return
        }
        if let size = entry.size, let free = Self.freeSpace(), size > free {
            notice = "Auf diesem Gerät ist nicht genug Speicher frei für „\(entry.name)“ (\(Self.bytes(size)))."
            return
        }
        // A folder of its own per file: the file keeps its name for the preview and the share sheet.
        let local = scratch.appendingPathComponent(UUID().uuidString, isDirectory: true).appendingPathComponent(entry.name)
        transfer = Transfer(name: entry.name, upload: false, total: entry.size)
        jobNumber += 1
        beginBackgroundTime()
        job = Task {
            defer {
                job = nil
                transfer = nil
                endBackgroundTime()
            }
            do {
                let c = try await live()
                try await c.download(entry.path, to: local) { done, total in
                    await self.progress(done, total)
                }
                if closed { return }
                fetched[key] = local
                transfer = nil
                hand(local, for: use)
            } catch is CancellationError {
                // "Abbrechen": nothing to say.
            } catch {
                if !closed { notice = "„\(entry.name)“ konnte nicht geladen werden. \(explain(error))" }
            }
        }
    }

    private func hand(_ url: URL, for use: Use) {
        switch use {
        case .preview: preview = url
        case .save: saving = Handout(url: url)
        case .share: sharing = Handout(url: url)
        }
    }

    private func progress(_ done: UInt64, _ total: UInt64?) {
        guard var t = transfer else { return }
        t.done = done
        if let total { t.total = total }
        transfer = t
    }

    // MARK: Uploading

    /// Sends the picked files into the folder shown, one after the other. A name
    /// that is taken is asked about first.
    func upload(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        guard job == nil else {
            notice = "Es läuft bereits eine Übertragung."
            return
        }
        let folder = path
        jobNumber += 1
        beginBackgroundTime()
        job = Task {
            defer {
                job = nil
                transfer = nil
                endBackgroundTime()
            }
            // The file picker is still on its way out; a question asked now would get lost.
            try? await Task.sleep(nanoseconds: 600_000_000)
            var problems: [String] = []
            // Unfinished parts a broken upload could not take away itself (SFTP).
            var leftovers: [String] = []
            files: for (i, url) in urls.enumerated() {
                if Task.isCancelled || closed { break }
                // Files from the picker are only readable between these two calls.
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                let picked = url.lastPathComponent
                do {
                    let values = try? url.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey])
                    if values?.isDirectory == true {
                        var target = picked
                        var merge = false
                        if try await run({ try await $0.exists(RemotePath.join(folder, picked)) }) {
                            switch await ask(picked, more: i < urls.count - 1, folder: true) {
                            case .replace: merge = true
                            case .keepBoth: target = try await run { try await $0.freeName(for: picked, in: folder) }
                            case .skip: continue files
                            case .stop: break files
                            }
                        }
                        problems += try await uploadFolder(url, to: RemotePath.join(folder, target), merge: merge)
                        transfer = nil
                        continue files
                    }
                    var name = picked
                    var replace = false
                    let wanted = RemotePath.join(folder, picked)
                    if try await run({ try await $0.exists(wanted) }) {
                        switch await ask(picked, more: i < urls.count - 1) {
                        case .replace: replace = true
                        case .keepBoth: name = try await run { try await $0.freeName(for: picked, in: folder) }
                        case .skip: continue files
                        case .stop: break files
                        }
                    }
                    transfer = Transfer(name: name, upload: true, total: (values?.fileSize).map { UInt64($0) }, number: i + 1, count: urls.count)
                    let c = try await live()
                    try await c.upload(from: url, to: RemotePath.join(folder, name), replace: replace) { done, total in
                        await self.progress(done, total)
                    }
                } catch is CancellationError {
                    break files
                } catch {
                    let (cause, left) = RemoteLeftover.split(error)
                    if let left { leftovers.append(left) }
                    problems.append("„\(picked)“: \(explain(cause))")
                    // Without a connection the rest would only fail the same way.
                    if !engine.saidNo(cause) { break files }
                }
                transfer = nil
            }
            transfer = nil
            if closed { return }
            // Signed in again, the unfinished parts go; one that cannot is named.
            for left in leftovers {
                do {
                    try await run { try await $0.removeFile(left) }
                } catch {
                    problems.append("Ein unvollständiger Rest liegt noch als „\(RemotePath.name(left))“ auf dem Server und kann gelöscht werden.")
                }
            }
            if path == folder { await load(folder, quiet: true) }
            if !problems.isEmpty {
                notice = "Nicht hochgeladen:\n" + problems.joined(separator: "\n")
            }
        }
    }

    /// One picked folder with everything in it: its folders are made on the server
    /// first, then its files go one after the other. `merge`: the folder is there
    /// already – what is missing is made, files of the same name are replaced.
    /// Returns what didn't go (a file the server refused); a lost connection or
    /// "Abbrechen" ends it with an error.
    private func uploadFolder(_ local: URL, to remote: String, merge: Bool) async throws -> [String] {
        let keys: [URLResourceKey] = [.isDirectoryKey, .isSymbolicLinkKey, .fileSizeKey]
        guard let walk = FileManager.default.enumerator(at: local, includingPropertiesForKeys: keys) else {
            throw RemoteFailure.local("Der Ordner ließ sich nicht lesen.")
        }
        let base = local.standardizedFileURL.pathComponents.count
        var folders: [String] = []
        var files: [(url: URL, rel: String, size: UInt64?)] = []
        while let item = walk.nextObject() as? URL {
            let v = try? item.resourceValues(forKeys: Set(keys))
            // A link could point anywhere, even back up – it is left out, as Finder's copy would.
            if v?.isSymbolicLink == true { continue }
            let rel = item.standardizedFileURL.pathComponents.dropFirst(base).joined(separator: "/")
            if rel.isEmpty { continue }
            if v?.isDirectory == true { folders.append(rel) } else { files.append((item, rel, (v?.fileSize).map { UInt64($0) })) }
        }
        let name = RemotePath.name(remote)
        if !merge { try await run { try await $0.makeFolder(remote) } }
        for rel in folders {
            if Task.isCancelled || closed { throw CancellationError() }
            let path = RemotePath.join(remote, rel)
            if merge, try await run({ try await $0.exists(path) }) { continue }
            try await run { try await $0.makeFolder(path) }
        }
        var problems: [String] = []
        for (n, f) in files.enumerated() {
            if Task.isCancelled || closed { throw CancellationError() }
            let path = RemotePath.join(remote, f.rel)
            transfer = Transfer(name: "\(name)/\(f.rel)", upload: true, total: f.size, number: n + 1, count: files.count)
            do {
                let c = try await live()
                try await c.upload(from: f.url, to: path, replace: merge) { done, total in
                    await self.progress(done, total)
                }
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                // Without a connection the rest would only fail the same way.
                let cause = RemoteLeftover.split(error).cause
                if !engine.saidNo(cause) { throw error }
                problems.append("„\(name)/\(f.rel)“: \(explain(cause))")
            }
        }
        return problems
    }

    private func ask(_ name: String, more: Bool, folder: Bool = false) async -> Answer {
        // An alert just answered is still on its way out.
        if Date().timeIntervalSince(answered) < 0.6 {
            try? await Task.sleep(nanoseconds: 500_000_000)
        }
        if Task.isCancelled || closed { return .stop }
        return await withCheckedContinuation { continuation in
            waiting = continuation
            conflict = Conflict(name: name, more: more, folder: folder)
        }
    }

    func answer(_ answer: Answer) {
        conflict = nil
        answered = Date()
        waiting?.resume(returning: answer)
        waiting = nil
    }

    /// The question went away without one of its buttons: that is "Abbrechen".
    /// (An upload must never wait for an answer nobody can give any more.)
    func conflictDismissed(_ id: UUID) {
        if conflict?.id == id { answer(.stop) }
    }

    /// "Abbrechen" on the transfer. A file half sent or half fetched is removed.
    func cancelTransfer() {
        guard let job else { return }
        job.cancel()
        transfer?.stopping = true
        if waiting != nil { answer(.stop) }
        // A connection that hangs never gets to notice: after a moment it is
        // closed, which ends everything on it. The next tap signs in again.
        let number = jobNumber
        Task {
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard self.job != nil, self.jobNumber == number, let c = connection else { return }
            connection = nil
            await c.close()
        }
    }

    // MARK: Helpers

    static func bytes(_ n: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(clamping: n), countStyle: .file)
    }

    private static func freeSpace() -> UInt64? {
        let values = try? FileManager.default.temporaryDirectory.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        return values?.volumeAvailableCapacityForImportantUsage.map { UInt64(max(0, $0)) }
    }

    /// Fetched files of a browser that never got to clean up (the app was ended).
    private static func removeLeftovers() {
        let fm = FileManager.default
        guard let items = try? fm.contentsOfDirectory(at: scratchBase, includingPropertiesForKeys: [.contentModificationDateKey]) else { return }
        for item in items {
            let date = (try? item.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantPast
            if Date().timeIntervalSince(date) > 86_400 { try? fm.removeItem(at: item) }
        }
    }
}

// MARK: - The screen

struct FilesScreen: View {
    let target: FilesTarget
    @EnvironmentObject var app: AppState
    @EnvironmentObject var lock: AppLock
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var model: FileBrowser
    @AppStorage("rc.files.showHidden") private var showHidden = false
    @State private var password = ""
    @State private var askPassword = false
    @State private var importing = false
    #if targetEnvironment(simulator)
    @MainActor static var previewUploaded = false
    #endif
    /// The picker is for one folder, not for files.
    @State private var importingFolder = false
    @State private var prompt: Prompt?
    @State private var promptTitle = ""
    @State private var typed = ""

    /// The questions that need a name or a yes.
    private enum Prompt {
        case newFolder
        case rename(RemoteEntry)
        case delete(RemoteEntry)
        case goTo
    }

    init(target: FilesTarget) {
        self.target = target
        _model = StateObject(wrappedValue: FileBrowser(host: target.host, kind: target.kind, rustdesk: target.rustdesk))
    }

    private var isShare: Bool { target.kind == .smb }

    /// The buttons answer the question themselves. This only catches the alert
    /// going away without one – a turn later, so a button pressed comes first.
    private var conflictShown: Binding<Bool> {
        Binding(get: { model.conflict != nil }, set: { shown in
            guard !shown, let id = model.conflict?.id else { return }
            Task { @MainActor in model.conflictDismissed(id) }
        })
    }

    private var visible: [RemoteEntry] {
        showHidden ? model.entries : model.entries.filter { !$0.name.hasPrefix(".") && !$0.isHidden }
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                statusBar
                content
            }
            .background(Theme.background)
            .navigationTitle("\(target.host.displayName) · \(isShare ? "Dateifreigabe" : "Dateien")")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { toolbar }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if let t = model.transfer {
                    TransferBar(transfer: t) { model.cancelTransfer() }
                }
            }
            .alert(model.conflict?.folder == true ? "Ordner gibt es schon" : "Datei gibt es schon", isPresented: conflictShown, presenting: model.conflict) { c in
                Button(c.folder ? "Zusammenführen" : "Ersetzen", role: .destructive) { model.answer(.replace) }
                Button("Beide behalten") { model.answer(.keepBoth) }
                if c.more {
                    Button("Überspringen") { model.answer(.skip) }
                }
                Button("Abbrechen", role: .cancel) { model.answer(.stop) }
            } message: { c in
                Text(c.folder
                     ? "Den Ordner „\(c.name)“ gibt es hier schon. „Zusammenführen“ legt den Inhalt hinein und überschreibt dabei Dateien gleichen Namens, „Beide behalten“ lädt den Ordner unter einem anderen Namen hoch."
                     : "„\(c.name)“ liegt bereits in diesem Ordner. „Ersetzen“ überschreibt die Datei auf dem Server, „Beide behalten“ lädt die neue unter einem anderen Namen hoch.")
            }
            .alert(promptTitle, isPresented: Binding(get: { prompt != nil }, set: { if !$0 { prompt = nil } }), presenting: prompt) { p in
                promptActions(p)
            } message: { p in
                Text(promptMessage(p))
            }
        }
        .alert("Passwort für \(model.address)", isPresented: $askPassword) {
            SecureField("Passwort", text: $password)
            Button("Verbinden") {
                model.connect(password: password)
                password = ""
            }
            Button("Abbrechen", role: .cancel) { password = "" }
        } message: {
            Text("Das Passwort wird nicht gespeichert.")
        }
        .alert("Hinweis", isPresented: Binding(get: { model.notice != nil }, set: { if !$0 { model.notice = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(model.notice ?? "")
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: importingFolder ? [.folder] : [.item], allowsMultipleSelection: !importingFolder) { result in
            switch result {
            case .success(let urls): model.upload(urls)
            case .failure(let error): model.notice = "Die Auswahl ließ sich nicht öffnen: \(error.localizedDescription)"
            }
        }
        .quickLookPreview($model.preview)
        .sheet(item: $model.saving) { handout in
            ExportPicker(url: handout.url) { model.saving = nil }
                .ignoresSafeArea()
        }
        .sheet(item: $model.sharing) { handout in
            ShareSheet(url: handout.url) { model.sharing = nil }
                .ignoresSafeArea()
        }
        // The app's lock screen lies under this cover: the same rule here, or the
        // files would show past it (locked, or hidden while in the app switcher).
        .overlay {
            if lock.locked || (lock.enabled && scenePhase != .active) { LockScreen() }
        }
        .onAppear { model.start(app: app) }
        .onDisappear {
            if model.nothingShown && !importing { model.shutdown() }
        }
        .onChange(of: model.phase, initial: true) { _, phase in
            if phase == .needsPassword { showPasswordPrompt() }
            #if targetEnvironment(simulator)
            // "--vorschau-hochladen <pfad>": once signed in, that file or folder (on the
            // Mac) goes up into the folder shown, as if it had been picked.
            let args = ProcessInfo.processInfo.arguments
            if phase == .ready, !Self.previewUploaded, let i = args.firstIndex(of: "--vorschau-hochladen"), args.indices.contains(i + 1) {
                Self.previewUploaded = true
                model.upload([URL(fileURLWithPath: args[i + 1])])
            }
            #endif
        }
        .onChange(of: app.isActive) { _, active in
            if active { model.appBecameActive() }
        }
    }

    // MARK: Parts

    private var statusBar: some View {
        HStack(spacing: 8) {
            Circle().fill(statusColor).frame(width: 8, height: 8)
            Text(model.address)
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 0)
            if model.loading || model.phase == .connecting { ProgressView().controlSize(.small) }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .background(Theme.surface)
    }

    private var statusColor: Color {
        switch model.phase {
        case .ready: return model.listError == nil ? Theme.accent : Theme.warn
        case .failed: return Theme.danger
        case .connecting, .needsPassword: return Theme.warn
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .ready:
            pathBar
            list
        case .connecting:
            message(title: "Verbinde mit \(model.address) …", text: nil, button: nil) {}
        case .needsPassword:
            message(title: "Wartet auf Passwort", text: target.kind == .rustdesk ? "Für RustDesk ist an diesem Host kein Kennwort gespeichert." : isShare ? "Für die Dateifreigabe dieses Hosts ist kein Passwort gespeichert." : "Für diesen Host ist weder ein Schlüssel noch ein Passwort gespeichert.", button: "Passwort eingeben") {
                showPasswordPrompt()
            }
        case .failed(let text):
            message(title: isShare ? "Die Dateifreigabe konnte nicht geöffnet werden" : "Die Dateien konnten nicht geöffnet werden", text: text, button: "Neu verbinden") {
                model.connect()
            }
        }
    }

    private func message(title: String, text: String?, button: String?, action: @escaping () -> Void) -> some View {
        VStack(spacing: 10) {
            Text(title).font(.headline).multilineTextAlignment(.center)
            if let text {
                Text(text).font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            if let button {
                Button(button, action: action).buttonStyle(.borderedProminent).foregroundStyle(Theme.terminal)
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// Where the list is: one step up, and every folder on the way as a button.
    private var pathBar: some View {
        let crumbs = RemotePath.crumbs(model.path)
        return HStack(spacing: 0) {
            Button { model.up() } label: {
                Image(systemName: "arrow.up").frame(width: 40, height: 34)
            }
            .disabled(model.path == "/")
            .accessibilityLabel("Eine Ebene höher")
            ScrollViewReader { proxy in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 2) {
                        ForEach(Array(crumbs.enumerated()), id: \.offset) { i, crumb in
                            if i > 1 {
                                Image(systemName: "chevron.right").font(.caption2).foregroundStyle(.tertiary)
                            }
                            Button(crumb.name) { model.open(crumb.path) }
                                .font(.system(.footnote, design: .monospaced))
                                .foregroundStyle(i == crumbs.count - 1 ? Color.primary : Theme.accent)
                                .padding(.horizontal, 5)
                                .padding(.vertical, 8)
                                .id(i)
                        }
                    }
                    .padding(.trailing, 12)
                }
                .onChange(of: model.path, initial: true) { _, path in
                    proxy.scrollTo(RemotePath.crumbs(path).count - 1, anchor: .trailing)
                }
            }
        }
        .buttonStyle(.borderless)
        .background(Theme.surface)
        .overlay(alignment: .top) { Theme.line.frame(height: 1) }
    }

    private var list: some View {
        let shown = visible
        let hidden = model.entries.count - shown.count
        return List {
            if let error = model.listError {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Der Ordner konnte nicht gelesen werden").font(.headline)
                        Text(error).font(.subheadline).foregroundStyle(.secondary)
                        Button("Noch einmal versuchen") { Task { await model.refresh() } }
                    }
                    .padding(.vertical, 6)
                }
            }
            Section {
                ForEach(shown) { entry in
                    row(entry)
                }
            } footer: {
                if model.listError == nil {
                    Text(footer(shown: shown.count, hidden: hidden))
                }
            }
        }
        .refreshable { await model.refresh() }
    }

    private func footer(shown: Int, hidden: Int) -> String {
        if model.atShareList {
            return shown == 0 ? "Der Server zeigt für diesen Benutzer keine Freigaben." : (shown == 1 ? "1 Freigabe" : "\(shown) Freigaben")
        }
        var text = shown == 0 ? "Dieser Ordner ist leer." : (shown == 1 ? "1 Eintrag" : "\(shown) Einträge")
        if hidden > 0 {
            text += shown == 0 ? " \(hidden) versteckte Einträge sind ausgeblendet." : " · \(hidden) versteckte ausgeblendet"
        }
        return text
    }

    private func row(_ entry: RemoteEntry) -> some View {
        Button {
            if entry.isDirectory { model.open(entry.path) } else { model.fetch(entry, for: .preview) }
        } label: {
            FileRow(entry: entry)
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            // A share in the list of shares is neither deleted nor renamed from here.
            if !model.atShareList {
                // Asks first, so not the kind of button that makes the row vanish.
                Button("Löschen") { ask(.delete(entry)) }.tint(Theme.danger)
                Button("Umbenennen") { ask(.rename(entry)) }.tint(.blue)
            }
        }
        .swipeActions(edge: .leading) {
            if !entry.isDirectory {
                Button("Sichern") { model.fetch(entry, for: .save) }.tint(Theme.accent)
            }
        }
        .contextMenu {
            if entry.isDirectory {
                Button("Öffnen", systemImage: "folder") { model.open(entry.path) }
            } else {
                Button("Vorschau", systemImage: "eye") { model.fetch(entry, for: .preview) }
                Button("In Dateien sichern", systemImage: "square.and.arrow.down") { model.fetch(entry, for: .save) }
                Button("Teilen", systemImage: "square.and.arrow.up") { model.fetch(entry, for: .share) }
            }
            if !model.atShareList {
                Button("Umbenennen", systemImage: "pencil") { ask(.rename(entry)) }
            }
            Button("Pfad kopieren", systemImage: "doc.on.doc") { UIPasteboard.general.string = entry.path }
            if !model.atShareList {
                Button("Löschen", systemImage: "trash", role: .destructive) { ask(.delete(entry)) }
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .cancellationAction) {
            Button("Schließen") {
                model.shutdown()
                dismiss()
            }
        }
        ToolbarItemGroup(placement: .topBarTrailing) {
            Menu {
                Button("Dateien hochladen …", systemImage: "doc.badge.arrow.up") {
                    importingFolder = false
                    importing = true
                }
                Button("Ordner hochladen …", systemImage: "folder") {
                    importingFolder = true
                    importing = true
                }
            } label: {
                Label("Hochladen", systemImage: "arrow.up.doc")
            }
            .disabled(model.phase != .ready || model.busy || model.atShareList)
            Menu {
                Button("Neuer Ordner", systemImage: "folder.badge.plus") { ask(.newFolder) }
                    .disabled(model.atShareList)
                Button("Aktualisieren", systemImage: "arrow.clockwise") { Task { await model.refresh() } }
                Divider()
                Button(isShare ? "Startordner" : "Heimatordner", systemImage: "house") { model.goHome() }
                Button("Gehe zu Pfad …", systemImage: "arrow.turn.down.right") { ask(.goTo) }
                Button("Pfad kopieren", systemImage: "doc.on.doc") { UIPasteboard.general.string = model.path }
                Divider()
                Toggle(isOn: $showHidden) {
                    Label("Versteckte Dateien zeigen", systemImage: "eye")
                }
                Divider()
                Button("Neu verbinden", systemImage: "arrow.triangle.2.circlepath") { model.connect() }
                    .disabled(model.busy)
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .disabled(model.phase != .ready)
        }
    }

    // MARK: Questions

    /// Asks for the password a moment later: right at the start this screen is
    /// still sliding in, and a question asked then can get lost.
    private func showPasswordPrompt() {
        askPassword = false
        Task {
            try? await Task.sleep(nanoseconds: 600_000_000)
            if model.phase == .needsPassword { askPassword = true }
        }
    }

    private func ask(_ p: Prompt) {
        switch p {
        case .newFolder:
            typed = ""
            promptTitle = "Neuer Ordner"
        case .rename(let e):
            typed = e.name
            promptTitle = "Umbenennen"
        case .delete(let e):
            promptTitle = "„\(e.name)“ löschen?"
        case .goTo:
            typed = model.path
            promptTitle = "Gehe zu Pfad"
        }
        prompt = p
    }

    @ViewBuilder
    private func promptActions(_ p: Prompt) -> some View {
        switch p {
        case .newFolder:
            TextField("Name", text: $typed).textInputAutocapitalization(.never).autocorrectionDisabled()
            Button("Anlegen") { model.makeFolder(typed) }
            Button("Abbrechen", role: .cancel) {}
        case .rename(let e):
            TextField("Name", text: $typed).textInputAutocapitalization(.never).autocorrectionDisabled()
            Button("Umbenennen") { model.rename(e, to: typed) }
            Button("Abbrechen", role: .cancel) {}
        case .delete(let e):
            Button("Löschen", role: .destructive) { model.delete(e) }
            Button("Abbrechen", role: .cancel) {}
        case .goTo:
            TextField(isShare ? "/freigabe/ordner" : "/pfad/zum/ordner", text: $typed).textInputAutocapitalization(.never).autocorrectionDisabled()
            Button("Öffnen") { model.go(to: typed) }
            Button("Abbrechen", role: .cancel) {}
        }
    }

    private func promptMessage(_ p: Prompt) -> String {
        switch p {
        case .newFolder: return "Wird in \(model.path) angelegt."
        case .rename(let e): return "Neuer Name für „\(e.name)“."
        case .delete(let e):
            if e.isLink { return "Die Verknüpfung wird auf dem Server gelöscht – nicht das, worauf sie zeigt. Das lässt sich nicht rückgängig machen." }
            if e.isDirectory { return "Der Ordner wird auf dem Server gelöscht, wenn er leer ist. Das lässt sich nicht rückgängig machen." }
            return "Die Datei wird auf dem Server gelöscht. Das lässt sich nicht rückgängig machen."
        case .goTo:
            if isShare { return "Ein Pfad auf dem Server: zuerst die Freigabe, dann die Ordner, z. B. /Daten/Bilder. „/“ zeigt die Freigaben." }
            return "Ein Pfad auf dem Server, z. B. /var/log oder ~/dokumente."
        }
    }
}

/// One file or folder in the list: picture, name, size and date.
struct FileRow: View {
    let entry: RemoteEntry

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: symbol)
                .font(.system(size: 16, weight: .medium))
                .foregroundStyle(entry.isDirectory ? Theme.accent : Theme.dim)
                .frame(width: 34, height: 34)
                .background((entry.isDirectory ? Theme.accent : Theme.dim).opacity(0.14), in: RoundedRectangle(cornerRadius: 8))
                .overlay(alignment: .bottomTrailing) {
                    if entry.isLink {
                        Image(systemName: "arrow.up.right.circle.fill")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.warn, Theme.background)
                            .offset(x: 3, y: 3)
                    }
                }
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.name).foregroundStyle(Color.primary).lineLimit(1).truncationMode(.middle)
                Text(detail)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            if entry.isDirectory {
                Image(systemName: "chevron.right").font(.footnote).foregroundStyle(.tertiary)
            }
        }
        .contentShape(Rectangle())
    }

    private var detail: String {
        var parts: [String] = []
        if entry.isDirectory {
            parts.append(entry.isLink ? "Verknüpfung · Ordner" : "Ordner")
        } else {
            if entry.isLink { parts.append("Verknüpfung") }
            if let size = entry.size { parts.append(FileBrowser.bytes(size)) }
        }
        if let date = entry.modified {
            parts.append(date.formatted(date: .numeric, time: .shortened))
        }
        return parts.joined(separator: " · ")
    }

    private var symbol: String {
        if entry.isDirectory { return "folder.fill" }
        let ext = entry.name.split(separator: ".").count > 1 ? (entry.name.split(separator: ".").last.map { $0.lowercased() } ?? "") : ""
        switch ext {
        case "txt", "md", "log", "conf", "cfg", "ini", "yml", "yaml", "json", "xml", "toml", "env", "csv": return "doc.text"
        case "sh", "bash", "zsh", "py", "rb", "pl", "js", "ts", "go", "rs", "swift", "c", "h", "cpp", "php", "ps1": return "chevron.left.forwardslash.chevron.right"
        case "jpg", "jpeg", "png", "gif", "heic", "webp", "bmp", "tif", "tiff", "svg": return "photo"
        case "mp4", "mov", "mkv", "avi", "webm", "m4v": return "film"
        case "mp3", "m4a", "wav", "flac", "ogg", "aac": return "music.note"
        case "zip", "gz", "tgz", "tar", "bz2", "xz", "7z", "rar", "zst": return "doc.zipper"
        case "pdf": return "doc.richtext"
        case "key", "pem", "crt", "cer", "pub": return "key"
        default: return "doc"
        }
    }
}

/// The transfer under way: what, how far, and the way out.
struct TransferBar: View {
    let transfer: FileBrowser.Transfer
    let cancel: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: transfer.upload ? "arrow.up.circle.fill" : "arrow.down.circle.fill")
                    .foregroundStyle(Theme.accent)
                Text(title).font(.subheadline).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 8)
                if transfer.stopping {
                    ProgressView().controlSize(.small)
                } else {
                    Button("Abbrechen", action: cancel).font(.subheadline)
                }
            }
            if let fraction = transfer.fraction {
                ProgressView(value: fraction).tint(Theme.accent)
            }
            Text(detail)
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Theme.surface)
        .overlay(alignment: .top) { Theme.line.frame(height: 1) }
    }

    private var title: String {
        var text = (transfer.upload ? "Lade hoch: " : "Lade: ") + transfer.name
        if transfer.count > 1 { text += " (\(transfer.number) von \(transfer.count))" }
        return text
    }

    private var detail: String {
        if transfer.stopping { return "Wird abgebrochen …" }
        guard let total = transfer.total, let fraction = transfer.fraction else {
            return FileBrowser.bytes(transfer.done)
        }
        return "\(FileBrowser.bytes(min(transfer.done, total))) von \(FileBrowser.bytes(total)) · \(Int(fraction * 100)) %"
    }
}

/// "In Dateien sichern": the system's picker for where a copy of the file goes.
/// Copies the file itself, so a large one never has to fit into memory.
struct ExportPicker: UIViewControllerRepresentable {
    let url: URL
    let done: () -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(done: done)
    }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ picker: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let done: () -> Void

        init(done: @escaping () -> Void) {
            self.done = done
        }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            done()
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
            done()
        }
    }
}

/// The share sheet for a fetched file (AirDrop, Mail, another app).
struct ShareSheet: UIViewControllerRepresentable {
    let url: URL
    let done: () -> Void

    func makeUIViewController(context: Context) -> UIActivityViewController {
        let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        sheet.completionWithItemsHandler = { _, _, _, _ in done() }
        return sheet
    }

    func updateUIViewController(_ sheet: UIActivityViewController, context: Context) {}
}
