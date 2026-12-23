import Foundation

// What the file browser needs from a server, whatever the server speaks: SFTP
// over an SSH connection (SFTPEngine.swift) or a file share over SMB
// (SMBEngine.swift). Nothing in here knows about either, or about the app's
// screens – so each engine can be tested on its own.

/// One entry of a folder on the server.
struct RemoteEntry: Identifiable, Hashable, Sendable {
    var name: String
    var path: String
    var isDirectory = false
    /// A symbolic link; `isDirectory`, `size` and `modified` then describe what it points to.
    var isLink = false
    var size: UInt64?
    var modified: Date?
    /// The permission bits (rwx for owner, group, others), without the file type.
    var permissions: UInt32?
    /// Marked as hidden by the server (a file share's "hidden" attribute). Names
    /// with a leading dot are hidden without it.
    var isHidden = false

    var id: String { path }

    /// Folders first, then by name the way a file manager sorts ("Datei 2" before "Datei 10").
    static func sorted(_ entries: [RemoteEntry]) -> [RemoteEntry] {
        entries.sorted {
            if $0.isDirectory != $1.isDirectory { return $0.isDirectory }
            return $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
    }
}

/// Paths on the server: always with "/", whatever the server runs on.
enum RemotePath {
    static func join(_ folder: String, _ name: String) -> String {
        folder.hasSuffix("/") ? folder + name : folder + "/" + name
    }

    static func parent(_ path: String) -> String {
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        guard parts.count > 1 else { return "/" }
        return "/" + parts.dropLast().joined(separator: "/")
    }

    static func name(_ path: String) -> String {
        path.split(separator: "/", omittingEmptySubsequences: true).last.map(String.init) ?? "/"
    }

    /// The steps from the root down to `path`, each with the path it stands for.
    static func crumbs(_ path: String) -> [(name: String, path: String)] {
        var out: [(name: String, path: String)] = [("/", "/")]
        var soFar = ""
        for part in path.split(separator: "/", omittingEmptySubsequences: true) {
            soFar += "/" + part
            out.append((String(part), soFar))
        }
        return out
    }

    /// A name a file or folder can have.
    static func isValidName(_ name: String) -> Bool {
        !name.isEmpty && name != "." && name != ".." && !name.contains("/") && !name.contains("\0")
    }

    /// "bericht.pdf" → "bericht 2.pdf": the name for a second file beside the first.
    static func numbered(_ name: String, _ n: Int) -> String {
        if let dot = name.lastIndex(of: "."), dot != name.startIndex {
            return "\(name[..<dot]) \(n)\(name[dot...])"
        }
        return "\(name) \(n)"
    }

    /// The name an upload is written under until it is complete.
    static func partName(_ name: String) -> String {
        let tag = String(UInt32.random(in: 0...0xffff_ffff), radix: 16)
        // Names are limited to 255 bytes on most servers.
        var stem = name
        while stem.utf8.count > 200 { stem.removeLast() }
        return "\(stem).rc-teil-\(tag)"
    }

    /// The name the file being replaced waits under while the new one takes its place
    /// (where the server cannot swap the two in one step).
    static func oldName(_ name: String) -> String {
        let tag = String(UInt32.random(in: 0...0xffff_ffff), radix: 16)
        var stem = name
        while stem.utf8.count > 200 { stem.removeLast() }
        return "\(stem).rc-alt-\(tag)"
    }
}

/// What can go wrong apart from what the server or the network report.
enum RemoteFailure: Error, Equatable {
    /// The browser was closed.
    case closed
    /// The connection went away (the server, the network, or iOS took it).
    case lost
    /// Something with this name is already there.
    case exists(String)
    /// The name belongs to a folder, so no file can take it.
    case isFolder(String)
    /// The name is not one a file can have.
    case badName(String)
    /// A file on this device could not be read or written.
    case local(String)
    /// The upload is complete on the server but could not get its final name.
    case leftAs(String)
    /// The file could not be replaced; the one that was there is untouched.
    case notReplaced(String)
    /// Replacing is not possible here without risking the file that is there.
    case noSafeReplace(String)
    /// The swap broke in the middle: the file that was there waits as `old`, the new
    /// one is complete as `new`; nothing is lost, nothing has the real name.
    case swapBroken(old: String, new: String)
    /// The file is replaced; what it replaced could not be removed and is still there.
    case oldLeftAs(String)

    var text: String {
        switch self {
        case .closed: return tr("Die Verbindung ist geschlossen.", "The connection is closed.")
        case .lost: return tr("Die Verbindung zum Server wurde getrennt.", "The connection to the server was lost.")
        case .exists(let n): return tr("„\(n)“ gibt es dort schon.", "“\(n)” already exists there.")
        case .isFolder(let n): return tr("„\(n)“ ist auf dem Server ein Ordner – eine Datei kann nicht so heißen.", "“\(n)” is a folder on the server – a file cannot have that name.")
        case .badName(let n): return tr("„\(n)“ ist kein gültiger Name.", "“\(n)” is not a valid name.")
        case .local(let t): return t
        case .leftAs(let n): return tr("Die Datei ist vollständig hochgeladen, ließ sich aber nicht umbenennen. Sie liegt als „\(n)“ im Ordner.", "The file was uploaded completely but could not be renamed. It is in the folder as “\(n)”.")
        case .notReplaced(let n): return tr("„\(n)“ ließ sich nicht ersetzen: Der Server hat den Austausch verweigert – etwa weil die Datei dort geöffnet oder schreibgeschützt ist oder der Ordner es nicht erlaubt. Die bisherige Datei ist unverändert.", "“\(n)” could not be replaced: the server refused the swap – for example because the file is open or write-protected there, or the folder does not allow it. The existing file is unchanged.")
        case .noSafeReplace(let n): return tr("„\(n)“ lässt sich hier nicht gefahrlos ersetzen: In diesem Ordner darf keine neue Datei daneben angelegt werden, oder Eigentümer und Rechte lassen sich nicht übernehmen. Direkt überschreiben würde die Datei bei einem Abbruch zerstören – deshalb bleibt sie, wie sie ist.", "“\(n)” cannot be replaced safely here: no new file may be created next to it in this folder, or owner and permissions cannot be carried over. Overwriting it directly would destroy the file if interrupted – so it stays as it is.")
        case .swapBroken(let old, let new): return tr("Der Austausch brach mittendrin ab. Verloren ist nichts: Die bisherige Datei liegt als „\(old)“ im Ordner, die neue vollständig als „\(new)“. Eine der beiden wieder auf den richtigen Namen umbenennen.", "The swap was interrupted midway. Nothing is lost: the previous file is in the folder as “\(old)”, the new one, complete, as “\(new)”. Rename one of the two back to the correct name.")
        case .oldLeftAs(let n): return tr("Die Datei ist ersetzt. Die bisherige Fassung ließ sich nicht entfernen und liegt noch als „\(n)“ im Ordner.", "The file has been replaced. The previous version could not be removed and is still in the folder as “\(n)”.")
        }
    }
}

/// An upload broke, and its unfinished part could not be taken away over the connection
/// it went over (that one is gone). Says where the part lies, so that whoever signs in
/// again can remove it, and what went wrong in the first place.
struct RemoteLeftover: Error {
    let path: String
    let cause: Error

    /// What went wrong, and – if something was left behind – where.
    static func split(_ error: Error) -> (cause: Error, left: String?) {
        if let l = error as? RemoteLeftover { return (l.cause, l.path) }
        return (error, nil)
    }
}

/// The last step of replacing a file where the server cannot put the new one in place
/// of the old in one step (SFTP's rename refuses a name that is taken): the old file
/// steps aside under another name, the new one takes its name, then the old one goes.
/// Whatever breaks in between – a refusal, the connection – the old file is still
/// there, under its name or the one it stepped aside to, and the error says which.
enum ReplaceSwap {
    /// `rename(from, to)` and `remove(path)` on the server, full paths.
    static func run(new: String, destination: String, old: String,
                    rename: (String, String) async throws -> Void,
                    remove: (String) async throws -> Void) async throws {
        // 1. The old file steps aside. If it cannot, it is untouched; the upload goes.
        do {
            try await rename(destination, old)
        } catch {
            let cause = error
            // If not even the upload can be taken away again, the line is gone:
            // then that is what happened, not a refusal.
            do { try await remove(new) } catch { throw cause }
            throw RemoteFailure.notReplaced(RemotePath.name(destination))
        }
        // 2. The new file takes the name. If it cannot, the old one comes back.
        do {
            try await rename(new, destination)
        } catch {
            do {
                try await rename(old, destination)
            } catch {
                throw RemoteFailure.swapBroken(old: RemotePath.name(old), new: RemotePath.name(new))
            }
            try? await remove(new)
            throw RemoteFailure.notReplaced(RemotePath.name(destination))
        }
        // 3. Only now does the old one go.
        do {
            try await remove(old)
        } catch {
            throw RemoteFailure.oldLeftAs(RemotePath.name(old))
        }
    }
}

/// Called with the bytes done and, if known, the bytes in all: at the start,
/// at most ten times a second on the way, and at the end.
typealias RemoteProgress = @Sendable (_ done: UInt64, _ total: UInt64?) async -> Void

/// One connection to a server's files. The file browser works on this alone.
protocol RemoteFiles: Actor {
    var isConnected: Bool { get }

    /// Closes the connection and with it everything running over it.
    func close() async

    /// The folder to start in.
    func home() async throws -> String
    /// The full path behind `path` (".." and the like taken out).
    func resolve(_ path: String) async throws -> String
    /// The folder's entries, folders first.
    func list(_ folder: String) async throws -> [RemoteEntry]
    /// What is at `path`, or `nil` if nothing is.
    func stat(_ path: String) async throws -> RemoteEntry?
    func exists(_ path: String) async throws -> Bool
    func makeFolder(_ path: String) async throws
    /// Renames or moves; never onto something that is already there.
    func rename(_ old: String, to new: String) async throws
    func removeFile(_ path: String) async throws
    /// Deletes a folder – an empty one only.
    func removeFolder(_ path: String) async throws
    /// The first of "name", "name 2", "name 3" … that is still free in `folder`.
    func freeName(for name: String, in folder: String) async throws -> String

    /// Fetches a file into `local`, piece by piece. Returns the number of bytes.
    /// A cancelled or failed download leaves no half file behind.
    @discardableResult
    func download(_ remote: String, to local: URL, progress: @escaping RemoteProgress) async throws -> UInt64
    /// Sends the file at `local` to `remote`, piece by piece. Returns the number
    /// of bytes. Nothing half-done ever carries the final name. Without `replace`
    /// an existing name is an error.
    @discardableResult
    func upload(from local: URL, to remote: String, replace: Bool, progress: @escaping RemoteProgress) async throws -> UInt64

    // What an error means. These are asked without a connection as well (signing
    // in can be what failed), so they belong to the kind of connection.

    /// What went wrong, in plain German; `nil` for errors this kind of connection
    /// has no words for.
    static func explain(_ error: Error) -> String?
    /// The connection is gone (as opposed to: the server said no). Asking again
    /// on a fresh connection can help.
    static func isConnectionLoss(_ error: Error) -> Bool
    /// The connection stands and the server refused this one request.
    static func saidNo(_ error: Error) -> Bool
    /// Deleting a folder failed because it is not empty.
    static func isFolderNotEmpty(_ error: Error) -> Bool
    /// The user name or the password was refused.
    static func isSignInRefused(_ error: Error) -> Bool
}

extension RemoteFiles {
    static func saidNo(_ error: Error) -> Bool {
        explain(error) != nil && !isConnectionLoss(error)
    }
}
