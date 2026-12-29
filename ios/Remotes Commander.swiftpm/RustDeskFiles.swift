import Foundation
import RDKern

// A RustDesk peer's files for the file browser (FilesScreen.swift), next to SFTP and
// SMB: a file session of RustDesk's own library (rdk_files_*), to the same peer the
// screen connects to. The peer answers everything asynchronously – a listing by its
// number, everything else by a job number – so each call here sends its request and
// then asks for the answer until it is there.

actor RustDeskFiles: RemoteFiles {
    /// What went wrong, in plain German, and what kind of thing it was.
    struct Failure: Error {
        enum Kind { case signIn, needsCode, lost, refused }
        let kind: Kind
        let text: String
    }

    private let link: RustDeskLink
    private let paths: RustDeskPaths
    private let start: String
    private var open = true

    private init(link: RustDeskLink, paths: RustDeskPaths, start: String) {
        self.link = link
        self.paths = paths
        self.start = start
    }

    var isConnected: Bool {
        open && link.status().0 == .connected
    }

    /// Signs in to the peer and waits for its home folder (which it sends on its own).
    static func connect(rendezvous: String, relay: String, key: String, peer: String, password: String, name: String, unproven: Unproven = .allow) async throws -> RustDeskFiles {
        guard let link = RustDeskLink.files(rendezvous: rendezvous, relay: relay, key: key, peer: peer, password: password, name: name) else {
            throw Failure(kind: .refused, text: tr("Dateien gehen über RustDesk nur mit RustDesks eigener Bibliothek – diese Fassung der App hat den eigenen Kern.", "Files via RustDesk only work with RustDesk's own library – this version of the app has its own core."))
        }
        // Signing in.
        var until = Date().addingTimeInterval(60)
        while true {
            let (s, text) = link.status()
            // The other end could not be checked: nothing was signed in yet (RustDeskProof.swift).
            if link.waitsUnproven, s != .failed, s != .closed {
                var go = unproven == .allow
                if unproven == .ask { go = await RustDeskProof.ask(peer) }
                guard go else {
                    link.close()
                    throw Failure(kind: .refused, text: RustDeskProof.refusal)
                }
                link.goOn()
                until = Date().addingTimeInterval(60)
                continue
            }
            switch s {
            case .connected:
                break
            case .needPassword:
                link.close()
                throw Failure(kind: .signIn, text: text.isEmpty ? tr("Die Gegenstelle verlangt das RustDesk-Kennwort.", "The remote peer requires the RustDesk password.") : text)
            case .need2fa, .need2faAgain:
                link.close()
                throw Failure(kind: .needsCode, text: tr("Die Gegenstelle verlangt den Zwei-Faktor-Code. Einmal am Bildschirm verbinden und „Diesem Gerät vertrauen“ wählen – danach gehen die Dateien ohne Code.", "The remote peer requires the two-factor code. Connect to the screen once and choose “Trust this device from now on” – after that, files work without a code."))
            case .failed, .closed:
                link.close()
                throw Failure(kind: .lost, text: text.isEmpty ? tr("Die Verbindung kam nicht zustande.", "The connection could not be established.") : text)
            case .connecting:
                if Date() > until {
                    link.close()
                    throw Failure(kind: .lost, text: tr("Die Gegenstelle antwortet nicht (60 s).", "The remote peer is not responding (60 s)."))
                }
                try await Task.sleep(for: .milliseconds(100))
                continue
            }
            break
        }
        // Who the peer is (Windows paths or not) and its home folder.
        var peerText = link.peer()
        var first: RustDeskListing?
        let wait = Date().addingTimeInterval(8)
        while Date() < wait {
            if peerText.isEmpty { peerText = link.peer() }
            if let l = RustDeskListing.parse(link.filesListing()), l.n > 0, l.error == nil {
                first = l
                break
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        let paths = RustDeskPaths(peer: peerText)
        let home = first.map { paths.local($0.path) } ?? "/"
        return RustDeskFiles(link: link, paths: paths, start: home)
    }

    func close() async {
        guard open else { return }
        open = false
        link.close()
    }

    func home() async throws -> String {
        start
    }

    func resolve(_ path: String) async throws -> String {
        paths.local(paths.remote(path))
    }

    func list(_ folder: String) async throws -> [RemoteEntry] {
        try alive()
        let before = RustDeskListing.parse(link.filesListing())?.n ?? 0
        link.filesList(paths.remote(folder))
        let until = Date().addingTimeInterval(20)
        while Date() < until {
            try await Task.sleep(for: .milliseconds(80))
            try alive()
            guard let l = RustDeskListing.parse(link.filesListing()), l.n > before else { continue }
            if let e = l.error { throw Failure(kind: .refused, text: tr("Der Ordner lässt sich nicht lesen: \(e)", "The folder cannot be read: \(e)")) }
            let shown = paths.local(l.path)
            return RemoteEntry.sorted(l.entries.map { e in
                RemoteEntry(name: e.name, path: RemotePath.join(shown, e.name), isDirectory: e.isFolder, isLink: e.isLink,
                            size: e.isFolder ? nil : e.size, modified: e.time > 0 ? Date(timeIntervalSince1970: TimeInterval(e.time)) : nil,
                            permissions: nil, isHidden: e.hidden)
            })
        }
        throw Failure(kind: .lost, text: tr("Die Gegenstelle hat den Ordner nicht geschickt (20 s).", "The remote peer did not send the folder (20 s)."))
    }

    func stat(_ path: String) async throws -> RemoteEntry? {
        let name = RemotePath.name(path)
        guard path != "/", !name.isEmpty else {
            return RemoteEntry(name: "/", path: "/", isDirectory: true)
        }
        return try await list(RemotePath.parent(path)).first { $0.name == name }
    }

    func exists(_ path: String) async throws -> Bool {
        try await stat(path) != nil
    }

    func makeFolder(_ path: String) async throws {
        try alive()
        try await finish(link.filesMakeFolder(paths.remote(path)))
    }

    func rename(_ old: String, to new: String) async throws {
        guard RemotePath.parent(old) == RemotePath.parent(new) else {
            throw RemoteFailure.local(tr("In einen anderen Ordner verschieben geht über RustDesk nicht – nur umbenennen.", "Moving to another folder does not work via RustDesk – only renaming."))
        }
        if try await exists(new) { throw RemoteFailure.exists(RemotePath.name(new)) }
        try await finish(link.filesRename(paths.remote(old), to: RemotePath.name(new)))
    }

    func removeFile(_ path: String) async throws {
        try alive()
        try await finish(link.filesRemove(paths.remote(path), folder: false))
    }

    func removeFolder(_ path: String) async throws {
        try alive()
        try await finish(link.filesRemove(paths.remote(path), folder: true))
    }

    func freeName(for name: String, in folder: String) async throws -> String {
        let taken = Set(try await list(folder).map { $0.name.lowercased() })
        var n = 1
        while taken.contains(RemotePath.numbered(name, n).lowercased()) { n += 1 }
        return RemotePath.numbered(name, n)
    }

    @discardableResult
    func download(_ remote: String, to local: URL, progress: @escaping RemoteProgress) async throws -> UInt64 {
        try alive()
        // RustDesk would ask about an existing file; a fetch always starts from nothing.
        try? FileManager.default.removeItem(at: local)
        let id = link.filesDownload(remote: paths.remote(remote), local: local.path)
        do {
            let size = try await transfer(id, known: nil, progress: progress)
            let written = (try? FileManager.default.attributesOfItem(atPath: local.path)[.size] as? UInt64) ?? nil
            return written ?? size
        } catch {
            // Nothing half-done stays behind (RustDesk's own unfinished name included).
            try? FileManager.default.removeItem(at: local)
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: local.path + ".download"))
            throw error
        }
    }

    @discardableResult
    func upload(from local: URL, to remote: String, replace: Bool, progress: @escaping RemoteProgress) async throws -> UInt64 {
        try alive()
        if !replace, try await exists(remote) { throw RemoteFailure.exists(RemotePath.name(remote)) }
        let size = (try? FileManager.default.attributesOfItem(atPath: local.path)[.size] as? UInt64) ?? nil
        let id = link.filesUpload(local: local.path, remote: paths.remote(remote), replace: replace)
        return try await transfer(id, known: size, progress: progress)
    }

    // MARK: Waiting for answers

    private func alive() throws {
        guard open else { throw RemoteFailure.closed }
        let (s, text) = link.status()
        if s == .failed || s == .closed {
            open = false
            throw Failure(kind: .lost, text: text.isEmpty ? RemoteFailure.lost.text : text)
        }
    }

    /// Waits for a short job (new folder, delete, rename).
    private func finish(_ id: Int32) async throws {
        guard id > 0 else { throw Failure(kind: .refused, text: tr("Die Gegenstelle hat die Anfrage nicht angenommen.", "The remote peer did not accept the request.")) }
        let until = Date().addingTimeInterval(20)
        while Date() < until {
            try alive()
            switch link.filesJob(id).state {
            case .done: return
            case .failed(let why): throw Failure(kind: .refused, text: why)
            case .running: try await Task.sleep(for: .milliseconds(60))
            }
        }
        throw Failure(kind: .lost, text: tr("Die Gegenstelle hat nicht geantwortet (20 s).", "The remote peer did not respond (20 s)."))
    }

    /// Waits for a transfer, reporting its progress; gives up when nothing moves for a
    /// minute. Cancelling the task stops the transfer.
    private func transfer(_ id: Int32, known: UInt64?, progress: @escaping RemoteProgress) async throws -> UInt64 {
        guard id > 0 else { throw Failure(kind: .refused, text: tr("Die Gegenstelle hat die Übertragung nicht angenommen.", "The remote peer did not accept the transfer.")) }
        var last: UInt64 = 0
        var moved = Date()
        var reported = Date.distantPast
        await progress(0, known)
        while true {
            if Task.isCancelled {
                link.filesCancel(id)
                throw CancellationError()
            }
            try alive()
            let job = link.filesJob(id)
            let total = job.total > 0 ? job.total : known
            switch job.state {
            case .done:
                let all = total ?? job.done
                await progress(all, total)
                return all
            case .failed(let why):
                throw Failure(kind: .refused, text: why)
            case .running:
                if job.done != last {
                    last = job.done
                    moved = Date()
                }
                if Date().timeIntervalSince(moved) > 60 {
                    link.filesCancel(id)
                    throw Failure(kind: .lost, text: tr("Die Übertragung steht seit einer Minute still.", "The transfer has been stalled for a minute."))
                }
                if Date().timeIntervalSince(reported) >= 0.1 {
                    reported = Date()
                    await progress(job.done, total)
                }
                try await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    // MARK: What an error means

    static func explain(_ error: Error) -> String? {
        if let f = error as? Failure { return f.text }
        if let r = error as? RemoteFailure { return r.text }
        return nil
    }

    static func isConnectionLoss(_ error: Error) -> Bool {
        if let f = error as? Failure { return f.kind == .lost }
        return (error as? RemoteFailure) == .lost
    }

    static func isFolderNotEmpty(_ error: Error) -> Bool {
        guard let f = error as? Failure else { return false }
        let t = f.text.lowercased()
        // Windows 145, macOS 66, Linux 39 – and the words, whichever language the peer has.
        return t.contains("not empty") || t.contains("nicht leer") || t.contains("os error 145") || t.contains("os error 66") || t.contains("os error 39")
    }

    static func isSignInRefused(_ error: Error) -> Bool {
        (error as? Failure)?.kind == .signIn
    }
}
