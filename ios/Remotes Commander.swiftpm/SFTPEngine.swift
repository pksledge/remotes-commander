import Foundation
// Citadel's SSH and SFTP handles are thread-safe in practice, but the package
// does not yet carry complete Swift 6 Sendable annotations.
@preconcurrency import Citadel
import NIOCore

// The part of the file browser that talks to the server: an SSH connection of
// its own, folders listed over SFTP, files moved in pieces. Nothing in here
// knows about the app's screens or its data – it gets the address, the user and
// the way to sign in handed over – so it can be tested without the app.

// What a folder entry is, how paths are written and the failures every kind of
// file connection shares are in RemoteFiles.swift.

/// The failures of a file connection, under the name this file has always used.
typealias SFTPFailure = RemoteFailure

enum SFTPText {
    /// What went wrong, in plain German – for everything SFTP itself can report.
    /// `nil` for other errors (signing in, the network); the caller has words for those.
    static func explain(_ error: Error) -> String? {
        if error is CancellationError { return tr("Abgebrochen.", "Canceled.") }
        if let e = error as? SFTPFailure { return e.text }
        if let s = error as? SFTPMessage.Status { return explain(s) }
        if let e = error as? SFTPError {
            switch e {
            case .errorStatus(let s): return explain(s)
            case .connectionClosed: return lost
            case .missingResponse: return tr("Der Server bietet keinen Dateizugriff (SFTP) an oder antwortet nicht.", "The server offers no file access (SFTP) or is not responding.")
            case .unsupportedVersion: return tr("Der Server spricht eine SFTP-Version, die die App nicht kennt.", "The server speaks an SFTP version the app does not know.")
            default: return tr("Der Server hat unerwartet geantwortet.", "The server gave an unexpected response.")
            }
        }
        if isConnectionLoss(error) { return lost }
        return nil
    }

    private static var lost: String { tr("Die Verbindung zum Server wurde getrennt.", "The connection to the server was lost.") }

    private static func explain(_ s: SFTPMessage.Status) -> String {
        switch s.errorCode {
        case .noSuchFile: return tr("Die Datei oder der Ordner wurde auf dem Server nicht gefunden.", "The file or folder was not found on the server.")
        case .permissionDenied: return tr("Keine Berechtigung – der angemeldete Benutzer darf das auf dem Server nicht.", "No permission – the signed-in user is not allowed to do that on the server.")
        case .noConnection, .connectionLost: return lost
        case .unsupportedOperation: return tr("Der Server unterstützt diesen Vorgang nicht.", "The server does not support this operation.")
        case .failure:
            // OpenSSH says just "Failure" for everything without a code of its own.
            let m = s.message.trimmingCharacters(in: .whitespacesAndNewlines)
            if m.isEmpty || m.lowercased() == "failure" { return tr("Der Server hat den Vorgang abgelehnt.", "The server refused the operation.") }
            return tr("Der Server hat den Vorgang abgelehnt (\(m)).", "The server refused the operation (\(m)).")
        default:
            return tr("Der Server meldet einen Fehler (\(s.errorCode.debugDescription)).", "The server reports an error (\(s.errorCode.debugDescription)).")
        }
    }

    /// The connection is gone (as opposed to: the server said no). Asking again
    /// on a fresh connection can help.
    static func isConnectionLoss(_ error: Error) -> Bool {
        if let s = error as? SFTPMessage.Status {
            return s.errorCode == .noConnection || s.errorCode == .connectionLost
        }
        if let e = error as? SFTPError {
            if case .connectionClosed = e { return true }
            if case .errorStatus(let s) = e { return isConnectionLoss(s) }
            return false
        }
        if let e = error as? SFTPFailure { return e == .closed || e == .lost }
        if let e = error as? ChannelError {
            switch e {
            case .alreadyClosed, .ioOnClosedChannel, .eof, .inputClosed, .outputClosed: return true
            default: return false
            }
        }
        // swift-nio-ssh's own words for a connection that is gone (its error type
        // is not public enough to ask it properly).
        let words = String(describing: error)
        return words.contains("creatingChannelAfterClosure") || words.contains("tcpShutdown")
    }
}

/// One SSH connection used for files only. Folders are browsed over one SFTP
/// channel; every transfer gets a channel of its own, so browsing goes on
/// while a file is on its way.
actor SFTPConnection {
    private let client: SSHClient
    private var browser: SFTPClient?
    private var opening: Task<SFTPClient, Error>?
    private var listings = 0
    private var busy = 0
    private var closed = false
    private let listingsPerChannel: Int

    /// Bytes asked for or sent with one request. Citadel cuts writes at 32 000
    /// bytes (swift-nio-ssh issue 99); OpenSSH's own client uses about the same.
    private static let piece = 32_000
    /// Requests on their way at the same time. One after the other, every piece
    /// would cost a full round trip to the server – slow over a distant line.
    private static let depth = 8

    private init(client: SSHClient, listingsPerChannel: Int) {
        self.client = client
        self.listingsPerChannel = max(1, listingsPerChannel)
    }

    /// Connects and opens the file channel. `hostKey` decides whether the server
    /// is the one expected; nothing in here trusts a server by itself.
    static func connect(
        host: String,
        port: Int,
        auth: SSHAuthenticationMethod,
        hostKey: SSHHostKeyValidator,
        listingsPerChannel: Int = 64
    ) async throws -> SFTPConnection {
        let client = try await SSHClient.connect(
            host: host,
            port: port,
            authenticationMethod: auth,
            hostKeyValidator: hostKey,
            reconnect: .never
        )
        let connection = SFTPConnection(client: client, listingsPerChannel: listingsPerChannel)
        do {
            // Now, not at the first listing: a server without SFTP is found out here.
            _ = try await connection.channel()
        } catch {
            await connection.close()
            throw error
        }
        return connection
    }

    var isConnected: Bool { !closed && client.isConnected }

    /// Nothing can be started on a connection that is closed or gone.
    private func alive() throws {
        if closed { throw SFTPFailure.closed }
        if !client.isConnected { throw SFTPFailure.lost }
    }

    /// Closes the connection and with it everything running over it.
    func close() async {
        closed = true
        browser = nil
        try? await client.close()
    }

    // MARK: Browsing

    /// The channel browsing goes over. Citadel never closes the handle of a
    /// folder it has listed, and a server only allows so many open at once
    /// (macOS: about 250). So after a number of listings the channel is
    /// replaced, which gives them all back.
    private func channel() async throws -> SFTPClient {
        try alive()
        if let opening { return try await opening.value }
        if let b = browser, b.isActive, !(listings >= listingsPerChannel && busy == 0) { return b }
        let old = browser
        browser = nil
        listings = 0
        let client = self.client
        let task = Task { try await client.openSFTP() }
        opening = task
        let fresh: SFTPClient
        do {
            fresh = try await task.value
        } catch {
            opening = nil
            throw error
        }
        opening = nil
        if closed {
            try? await fresh.close()
            throw SFTPFailure.closed
        }
        browser = fresh
        if let old { Task { try? await old.close() } }
        return fresh
    }

    private func browse<T: Sendable>(_ work: @Sendable (SFTPClient) async throws -> T) async throws -> T {
        let sftp = try await channel()
        busy += 1
        defer { busy -= 1 }
        return try await work(sftp)
    }

    /// The folder the server starts in: the user's home.
    func home() async throws -> String {
        try await browse { try await $0.getRealPath(atPath: ".") }
    }

    /// The full path behind `path` ("..", "~"-less relative paths, links resolved by the server).
    func resolve(_ path: String) async throws -> String {
        try await browse { try await $0.getRealPath(atPath: path) }
    }

    /// The folder's entries, folders first. Links are followed once, to know
    /// whether they lead to a folder.
    func list(_ folder: String) async throws -> [RemoteEntry] {
        let sftp = try await channel()
        busy += 1
        listings += 1
        defer { busy -= 1 }
        var out: [RemoteEntry] = []
        for packet in try await sftp.listDirectory(atPath: folder) {
            for c in packet.components where c.filename != "." && c.filename != ".." {
                var e = RemoteEntry(name: c.filename, path: RemotePath.join(folder, c.filename))
                Self.fill(&e, from: c.attributes, longname: c.longname)
                out.append(e)
            }
        }
        // A folder like /usr/lib is full of links: several at a time.
        let links = out.indices.filter { out[$0].isLink }
        var start = 0
        while start < links.count {
            let batch = links[start..<min(start + 16, links.count)]
            start += 16
            await withTaskGroup(of: (Int, SFTPFileAttributes?).self) { group in
                for i in batch {
                    let path = out[i].path
                    group.addTask { (i, try? await sftp.getAttributes(at: path)) }
                }
                for await (i, target) in group {
                    guard let target else { continue } // a link to nowhere stays as it is
                    Self.fill(&out[i], from: target, longname: "")
                    out[i].isLink = true
                }
            }
        }
        return RemoteEntry.sorted(out)
    }

    /// What is at `path` (links followed), or `nil` if nothing is.
    func stat(_ path: String) async throws -> RemoteEntry? {
        try await browse { try await Self.stat($0, path) }
    }

    func exists(_ path: String) async throws -> Bool {
        try await stat(path) != nil
    }

    func makeFolder(_ path: String) async throws {
        guard RemotePath.isValidName(RemotePath.name(path)) else { throw SFTPFailure.badName(RemotePath.name(path)) }
        if try await exists(path) { throw SFTPFailure.exists(RemotePath.name(path)) }
        try await browse { try await $0.createDirectory(atPath: path) }
    }

    /// Renames or moves; never onto something that is already there.
    func rename(_ old: String, to new: String) async throws {
        guard RemotePath.isValidName(RemotePath.name(new)) else { throw SFTPFailure.badName(RemotePath.name(new)) }
        // Only a change of capitals: on a server that doesn't tell them apart the
        // "other" name is the file itself.
        if old.lowercased() != new.lowercased(), try await exists(new) {
            throw SFTPFailure.exists(RemotePath.name(new))
        }
        try await browse { try await $0.rename(at: old, to: new) }
    }

    /// Deletes a file (or a link, whatever it points to).
    func removeFile(_ path: String) async throws {
        try await browse { try await $0.remove(at: path) }
    }

    /// Deletes a folder; the server only does that for an empty one.
    func removeFolder(_ path: String) async throws {
        try await browse { try await $0.rmdir(at: path) }
    }

    /// The first of "name", "name 2", "name 3" … that is still free in `folder`.
    func freeName(for name: String, in folder: String) async throws -> String {
        if try await !exists(RemotePath.join(folder, name)) { return name }
        for n in 2...999 {
            let candidate = RemotePath.numbered(name, n)
            if try await !exists(RemotePath.join(folder, candidate)) { return candidate }
        }
        throw SFTPFailure.exists(name)
    }

    // MARK: Transfers

    /// Called with the bytes done and, if known, the bytes in all: at the start,
    /// at most ten times a second on the way, and at the end.
    typealias Progress = RemoteProgress

    /// Fetches a file into `local`, piece by piece. Returns the number of bytes.
    /// A cancelled or failed download leaves no half file behind.
    @discardableResult
    func download(_ remote: String, to local: URL, progress: @escaping Progress = { _, _ in }) async throws -> UInt64 {
        try alive()
        let sftp = try await client.openSFTP()
        do {
            let bytes = try await Self.pull(sftp, remote, local, progress)
            try? await sftp.close()
            return bytes
        } catch {
            try? await sftp.close()
            try? FileManager.default.removeItem(at: local)
            throw Task.isCancelled ? CancellationError() : error
        }
    }

    /// Sends the file at `local` to `remote`, piece by piece. Returns the number
    /// of bytes. It is written beside the final name and renamed when complete,
    /// so nothing half-done ever carries that name. With `replace` a file already
    /// there is replaced – only once the new one has arrived in full, and the new
    /// one keeps the owner and the rights of the old one. The old file is never
    /// gone before the new one has its name (ReplaceSwap). Where the server allows
    /// neither a second file nor handing it to that owner, nothing is replaced:
    /// writing into the existing file could leave it half. Without `replace` an
    /// existing name is an error.
    @discardableResult
    func upload(from local: URL, to remote: String, replace: Bool, progress: @escaping Progress = { _, _ in }) async throws -> UInt64 {
        try alive()
        guard RemotePath.isValidName(RemotePath.name(remote)) else { throw SFTPFailure.badName(RemotePath.name(remote)) }
        let sftp = try await client.openSFTP()
        do {
            let bytes = try await Self.push(sftp, local, remote, replace, progress)
            try? await sftp.close()
            return bytes
        } catch {
            try? await sftp.close()
            throw Task.isCancelled ? CancellationError() : error
        }
    }

    // MARK: The work itself (not on the actor: browsing must not wait for it)

    private static func stat(_ sftp: SFTPClient, _ path: String) async throws -> RemoteEntry? {
        guard let a = try await attributes(sftp, path) else { return nil }
        var e = RemoteEntry(name: RemotePath.name(path), path: path)
        fill(&e, from: a, longname: "")
        return e
    }

    /// Takes kind, size and date from what the server tells about an entry.
    private static func fill(_ e: inout RemoteEntry, from a: SFTPFileAttributes, longname: String) {
        if let p = a.permissions, p & 0o170000 != 0 {
            let type = p & 0o170000
            e.isDirectory = type == 0o040000
            e.isLink = type == 0o120000
            e.permissions = p & 0o7777
        } else {
            // No file type in the answer: the line as `ls -l` shows it starts with it.
            e.isDirectory = longname.hasPrefix("d")
            e.isLink = longname.hasPrefix("l")
            e.permissions = a.permissions.map { $0 & 0o7777 }
        }
        e.size = e.isDirectory ? nil : a.size
        e.modified = a.accessModificationTime?.modificationTime
    }

    private static func pull(_ sftp: SFTPClient, _ remote: String, _ local: URL, _ progress: Progress) async throws -> UInt64 {
        let file = try await sftp.openFile(filePath: remote, flags: .read)
        do {
            let total = (try? await file.readAttributes())?.size
            let output: FileHandle
            do {
                try FileManager.default.createDirectory(at: local.deletingLastPathComponent(), withIntermediateDirectories: true)
                guard FileManager.default.createFile(atPath: local.path, contents: nil) else {
                    throw CocoaError(.fileWriteUnknown)
                }
                output = try FileHandle(forWritingTo: local)
            } catch {
                throw SFTPFailure.local(tr("Die Datei ließ sich auf diesem Gerät nicht anlegen: \(error.localizedDescription)", "The file could not be created on this device: \(error.localizedDescription)"))
            }
            defer { try? output.close() }

            // Several requests ahead, answers taken in order.
            var waiting: [(offset: UInt64, task: Task<ByteBuffer, Error>)] = []
            defer { for w in waiting { w.task.cancel() } }
            var next: UInt64 = 0
            var written: UInt64 = 0
            var reported = ContinuousClock.now
            await progress(0, total)
            while true {
                try Task.checkCancellation()
                // Not past the known end – but always one request, which is what
                // finds the end (and reads files that claim to be empty, like /proc).
                while waiting.count < depth, waiting.isEmpty || total == nil || next < total! {
                    let at = next
                    waiting.append((at, Task { try await file.read(from: at, length: UInt32(piece)) }))
                    next += UInt64(piece)
                }
                let first = waiting.removeFirst()
                var buffer = try await first.task.value
                // A server may give less than asked for: get the rest of this
                // piece before the next one, or there would be a hole.
                while buffer.readableBytes > 0 && buffer.readableBytes < piece {
                    let more = try await file.read(from: first.offset + UInt64(buffer.readableBytes), length: UInt32(piece - buffer.readableBytes))
                    if more.readableBytes == 0 { break }
                    buffer.writeImmutableBuffer(more)
                }
                if buffer.readableBytes > 0 {
                    do {
                        // Foundation's file calls leave temporary objects behind; without
                        // a pool of their own they pile up for as long as the loop runs.
                        try autoreleasepool { try output.write(contentsOf: Data(buffer.readableBytesView)) }
                    } catch {
                        throw SFTPFailure.local(tr("Die Datei ließ sich auf diesem Gerät nicht schreiben – ist der Speicher voll? (\(error.localizedDescription))", "The file could not be written on this device – is the storage full? (\(error.localizedDescription))"))
                    }
                    written += UInt64(buffer.readableBytes)
                    if ContinuousClock.now - reported > .milliseconds(100) {
                        reported = ContinuousClock.now
                        await progress(written, total)
                    }
                }
                if buffer.readableBytes < piece { break } // the end of the file
            }
            await progress(written, total)
            try await file.close()
            return written
        } catch {
            try? await file.close()
            throw error
        }
    }

    private static func push(_ sftp: SFTPClient, _ local: URL, _ remote: String, _ replace: Bool, _ progress: Progress) async throws -> UInt64 {
        let name = RemotePath.name(remote)
        let old = try await attributes(sftp, remote)
        // Where the bytes go in the end. For a link that is the file it points
        // to: the content is replaced, the link stays a link.
        var destination = remote
        if let old {
            if (old.permissions ?? 0) & 0o170000 == 0o040000 { throw SFTPFailure.isFolder(name) }
            if !replace { throw SFTPFailure.exists(name) }
            if let real = try? await sftp.getRealPath(atPath: remote),
               let folder = try? await sftp.getRealPath(atPath: RemotePath.parent(remote)),
               real != RemotePath.join(folder, name) {
                destination = real
            }
        }
        let input: FileHandle
        do {
            input = try FileHandle(forReadingFrom: local)
        } catch {
            throw SFTPFailure.local(tr("„\(local.lastPathComponent)“ ließ sich auf diesem Gerät nicht lesen: \(error.localizedDescription)", "“\(local.lastPathComponent)” could not be read on this device: \(error.localizedDescription)"))
        }
        defer { try? input.close() }
        let total = (try? local.resourceValues(forKeys: [.fileSizeKey]))?.fileSize.map { UInt64($0) }

        // Written beside the final name first: a broken or cancelled upload then
        // neither leaves half a file under that name nor costs the one it replaces.
        let part = RemotePath.join(RemotePath.parent(destination), RemotePath.partName(RemotePath.name(destination)))
        var beside: SFTPFile?
        if let old {
            // The new file has to be the twin of the old one before it may take
            // its place: same owner and group, same rights. Otherwise a file
            // replaced as root would belong to root afterwards, and whoever it
            // belonged to (the user of a container, say) could no longer read it.
            if let f = try? await sftp.openFile(filePath: part, flags: [.write, .create, .truncate]) {
                do {
                    if let owner = old.uidgid {
                        var a = SFTPFileAttributes()
                        a.uidgid = owner
                        try await sftp.setAttributes(at: part, to: a)
                    }
                    if let p = old.permissions {
                        // After the owner: handing a file over clears some of the bits.
                        var a = SFTPFileAttributes()
                        a.permissions = p & 0o7777
                        try await sftp.setAttributes(at: part, to: a)
                    }
                    beside = f
                } catch {
                    try? await f.close()
                    try? await sftp.remove(at: part)
                }
            }
        } else {
            beside = try await sftp.openFile(filePath: part, flags: [.write, .create, .truncate])
        }
        // No twin possible (no new files allowed in this folder, or the file
        // belongs to someone it cannot be handed to): the only way left would be
        // writing into the existing file, as scp does – and a transfer that breaks
        // then leaves it empty or half. So it stays as it is, and the person is told.
        guard let file = beside else { throw SFTPFailure.noSafeReplace(name) }

        var sent: UInt64 = 0
        do {
            var reported = ContinuousClock.now
            await progress(0, total)
            while true {
                try Task.checkCancellation()
                let data: Data
                do {
                    data = try autoreleasepool { try input.read(upToCount: piece * depth) ?? Data() }
                } catch {
                    throw SFTPFailure.local(tr("„\(local.lastPathComponent)“ ließ sich auf diesem Gerät nicht lesen: \(error.localizedDescription)", "“\(local.lastPathComponent)” could not be read on this device: \(error.localizedDescription)"))
                }
                if data.isEmpty { break }
                let base = sent
                try await withThrowingTaskGroup(of: Void.self) { group in
                    var start = 0
                    while start < data.count {
                        let count = min(piece, data.count - start)
                        let from = data.startIndex + start
                        let slice = ByteBuffer(bytes: data[from..<(from + count)])
                        let at = base + UInt64(start)
                        group.addTask { try await file.write(slice, at: at) }
                        start += count
                    }
                    try await group.waitForAll()
                }
                sent += UInt64(data.count)
                if ContinuousClock.now - reported > .milliseconds(100) {
                    reported = ContinuousClock.now
                    await progress(sent, total)
                }
            }
            await progress(sent, total)
            try await file.close()
        } catch {
            try? await file.close()
            let cause = error
            do {
                try await sftp.remove(at: part)
            } catch {
                // The line is gone: whoever signs in again takes the part away.
                throw RemoteLeftover(path: part, cause: cause)
            }
            throw cause
        }

        if old != nil {
            // SFTP's rename refuses a name that is taken, so the old file steps aside
            // first and goes only when the new one has its name (ReplaceSwap).
            let aside = RemotePath.join(RemotePath.parent(destination), RemotePath.oldName(RemotePath.name(destination)))
            try await ReplaceSwap.run(new: part, destination: destination, old: aside,
                                      rename: { try await sftp.rename(at: $0, to: $1) },
                                      remove: { try await sftp.remove(at: $0) })
        } else {
            do {
                try await sftp.rename(at: part, to: destination)
            } catch {
                throw SFTPFailure.leftAs(RemotePath.name(part))
            }
        }
        return sent
    }

    /// What the server knows about `path` (links followed), or `nil` if nothing is there.
    private static func attributes(_ sftp: SFTPClient, _ path: String) async throws -> SFTPFileAttributes? {
        do {
            return try await sftp.getAttributes(at: path)
        } catch let s as SFTPMessage.Status where s.errorCode == .noSuchFile {
            return nil
        }
    }
}

// The file browser works on any `RemoteFiles`; this is what it asks about errors.
extension SFTPConnection: RemoteFiles {
    static func explain(_ error: Error) -> String? { SFTPText.explain(error) }

    static func isConnectionLoss(_ error: Error) -> Bool { SFTPText.isConnectionLoss(error) }

    /// OpenSSH says just "Failure" when a folder that is to go still has something in it.
    static func isFolderNotEmpty(_ error: Error) -> Bool {
        (error as? SFTPMessage.Status)?.errorCode == .failure
    }

    static func isSignInRefused(_ error: Error) -> Bool {
        String(describing: error).lowercased().contains("auth")
    }
}
