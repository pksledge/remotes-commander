import Foundation
import os
import AMSMB2

// The part of the file browser that talks to a file share (SMB 2 and 3): signing
// in, shares and folders listed, files moved in pieces. Like SFTPEngine.swift it
// knows nothing about the app's screens or its data, so it can be tested
// without the app.
//
// The protocol itself is AMSMB2's (libsmb2 underneath, LGPL 2.1), built from
// the copy in ios/vendor/AMSMB2 – see HERKUNFT.md there for what was changed.
// Its manager is safe to use from several tasks, keeps a time limit for every
// answer and lets a transfer be stopped between two pieces of 1 MiB.
//
// Paths look like the ones of an SSH host: "/" is the server (its shares are
// the folders in it), "/Freigabe/ordner/datei" a file on the share "Freigabe".

/// Where to sign in, and as whom.
struct SMBLogin: Sendable {
    var host: String
    var port = 445
    /// As typed in the host: "benutzer", "DOMÄNE\benutzer" or "benutzer@domäne".
    /// Empty: as a guest.
    var user: String
    var password: String
}

// The password must never end up in a log or an error text: whatever prints a
// login prints this.
extension SMBLogin: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    var description: String { tr("\(user.isEmpty ? "Gast" : user)@\(host)", "\(user.isEmpty ? "Guest" : user)@\(host)") + (port == 445 ? "" : ":\(port)") }
    var debugDescription: String { description }
    var customMirror: Mirror { Mirror(self, children: ["host": host, "port": port, "user": user]) }
}

/// How long a server gets, in seconds, before the line counts as dead.
struct SMBPatience: Sendable {
    /// Connecting and signing in.
    var signIn = 15.0
    /// One answer while browsing.
    var answer = 30.0
    /// One piece of a transfer.
    var piece = 45.0
}

enum SMBAccount {
    /// What a typed user name can mean, the most likely first. "DOMÄNE\benutzer"
    /// is the user of that domain. "benutzer@domäne" is first tried as it stands
    /// (a Microsoft account or a domain's sign-in name is exactly that) and then
    /// as the user of that domain.
    static func readings(_ typed: String) -> [(user: String, domain: String)] {
        let name = typed.trimmingCharacters(in: .whitespaces)
        if name.isEmpty { return [("guest", "")] }
        if let slash = name.firstIndex(where: { $0 == "\\" || $0 == "/" }) {
            let user = String(name[name.index(after: slash)...])
            return [(user.isEmpty ? name : user, String(name[..<slash]))]
        }
        if let at = name.lastIndex(of: "@"), at != name.startIndex, name.index(after: at) != name.endIndex {
            return [(name, ""), (String(name[..<at]), String(name[name.index(after: at)...]))]
        }
        return [(name, "")]
    }
}

/// What can go wrong with a file share, apart from what `RemoteFailure` covers.
enum SMBFailure: Error, Equatable {
    enum Reach: Equatable { case refused, unknownName, noRoute, other(String) }

    /// No connection to the server at all.
    case unreachable(Reach)
    /// The server (or the network) stopped answering.
    case timeout
    /// The server ended the connection when asked for SMB 2 or 3: an SMB 1
    /// server, or nothing that speaks SMB at all.
    case smb1Only
    /// User name or password refused.
    case signIn
    /// Signing in refused for a reason the server names (account locked, …).
    case account(UInt32)
    /// The server wants signed messages but took the user only as a guest.
    case guestSigning
    case shareNotFound(String)
    case shareDenied(String)
    /// The server does not tell which shares it has; with the reason as a
    /// sentence, if there is one to give.
    case noShareList(String)
    /// Asked of the list of shares what only works inside a share.
    case shareLevel
    case badName(String)
    /// The server said no to a request, with this status (an NTSTATUS value).
    case status(UInt32)
    /// Something the library reports and nothing above fits; in its own words.
    case other(String)
}

enum SMBText {
    private static var lost: String { tr("Die Verbindung zum Server wurde getrennt.", "The connection to the server was lost.") }

    /// What went wrong, in plain German. Has words for everything that comes
    /// out of `SMBConnection`.
    static func explain(_ error: Error) -> String? {
        if error is CancellationError { return tr("Abgebrochen.", "Canceled.") }
        if let e = error as? RemoteFailure { return e.text }
        if let e = error as? SMBFailure { return explain(e) }
        return nil
    }

    private static func explain(_ e: SMBFailure) -> String {
        switch e {
        case .unreachable(.refused):
            return tr("Der Server nimmt keine Verbindung für Dateifreigaben an (SMB, Port 445). Ist dort eine Freigabe eingerichtet?", "The server does not accept connections for file shares (SMB, port 445). Is a share set up there?")
        case .unreachable(.unknownName): return tr("Der Servername wurde nicht gefunden.", "The server name was not found.")
        case .unreachable(.noRoute): return tr("Kein Netz zum Server.", "No network route to the server.")
        case .unreachable(.other(let t)): return tr("Keine Verbindung zum Server (\(t)).", "No connection to the server (\(t)).")
        case .timeout: return tr("Der Server antwortet nicht.", "The server is not responding.")
        case .smb1Only:
            return tr("Der Server hat die Verbindung beim Aushandeln beendet. Vermutlich spricht er nur das veraltete SMB 1 – die App braucht SMB 2 oder 3.", "The server ended the connection during negotiation. It probably only speaks the outdated SMB 1 – the app needs SMB 2 or 3.")
        case .signIn: return tr("Anmeldung abgelehnt – Benutzer oder Kennwort stimmt nicht.", "Login rejected – user or password is incorrect.")
        case .account(let s): return account(s)
        case .guestSigning:
            return tr("Der Server verlangt signierte Nachrichten, hat die Anmeldung aber nur als Gast angenommen. Stimmen Benutzername und Kennwort?", "The server requires signed messages but accepted the login only as a guest. Are the username and password correct?")
        case .shareNotFound(let n): return tr("Die Freigabe „\(n)“ gibt es auf dem Server nicht.", "The share “\(n)” does not exist on the server.")
        case .shareDenied(let n): return tr("Kein Zugriff auf die Freigabe „\(n)“ – der angemeldete Benutzer darf sie nicht öffnen.", "No access to the share “\(n)” – the signed-in user is not allowed to open it.")
        case .noShareList(let why):
            return tr("Der Server zeigt seine Freigaben nicht an. ", "The server does not list its shares. ") + (why.isEmpty ? "" : why + " ")
                + tr("Bitte die Freigabe am Host eintragen (Host bearbeiten › Dateifreigabe).", "Please enter the share in the host (Edit host › File share).")
        case .shareLevel: return tr("Das geht nur in einer Freigabe – bitte zuerst eine öffnen.", "That only works inside a share – please open one first.")
        case .badName(let n):
            return tr("„\(n)“ kann auf einer Freigabe nicht so heißen. Nicht erlaubt sind dort \\ / : * ? \" < > |", "“\(n)” is not a valid name on a share. Not allowed there: \\ / : * ? \" < > |")
        case .status(let s): return explain(status: s)
        case .other(let t): return tr("Der Server meldet einen Fehler (\(t)).", "The server reports an error (\(t)).")
        }
    }

    /// Why signing in was refused although the password may be right.
    private static func account(_ status: UInt32) -> String {
        switch status {
        case 0xC000_0072: return tr("Anmeldung abgelehnt – das Benutzerkonto ist auf dem Server deaktiviert.", "Login rejected – the user account is disabled on the server.")
        case 0xC000_0234: return tr("Anmeldung abgelehnt – das Benutzerkonto ist auf dem Server gesperrt (zu viele Fehlversuche).", "Login rejected – the user account is locked on the server (too many failed attempts).")
        case 0xC000_0071, 0xC000_0224: return tr("Anmeldung abgelehnt – das Kennwort ist abgelaufen und muss am Server erneuert werden.", "Login rejected – the password has expired and must be renewed on the server.")
        case 0xC000_0193: return tr("Anmeldung abgelehnt – das Benutzerkonto ist abgelaufen.", "Login rejected – the user account has expired.")
        case 0xC000_006E: return tr("Anmeldung abgelehnt – der Server lässt dieses Konto über das Netz nicht zu (zum Beispiel ein Konto ohne Kennwort).", "Login rejected – the server does not allow this account over the network (for example an account without a password).")
        case 0xC000_006F, 0xC000_0070, 0xC000_015B: return tr("Anmeldung abgelehnt – der Server lässt dieses Konto von hier oder zu dieser Zeit nicht zu.", "Login rejected – the server does not allow this account from here or at this time.")
        case 0xC000_0022: return tr("Der Server verweigert die Anmeldung.", "The server refuses the login.")
        case 0xC000_00BB: return tr("Der Server lehnt die Art der Anmeldung ab (die App meldet sich mit Benutzer und Kennwort über NTLM an).", "The server rejects the type of login (the app signs in with user and password via NTLM).")
        default: return tr("Anmeldung abgelehnt (\(hex(status))).", "Login rejected (\(hex(status))).")
        }
    }

    /// The server's answer to a request (an NTSTATUS value).
    private static func explain(status: UInt32) -> String {
        switch status {
        case 0xC000_0034, 0xC000_003A, 0xC000_000F: return tr("Die Datei oder der Ordner wurde auf dem Server nicht gefunden.", "The file or folder was not found on the server.")
        case 0xC000_0022: return tr("Keine Berechtigung – der angemeldete Benutzer darf das auf dem Server nicht.", "No permission – the signed-in user is not allowed to do that on the server.")
        case 0xC000_0035: return tr("Etwas mit diesem Namen gibt es dort schon.", "Something with this name already exists there.")
        case 0xC000_0033, 0xC000_0039: return tr("Diesen Namen lässt der Server nicht zu.", "The server does not allow this name.")
        case 0xC000_0043, 0xC000_0054: return tr("Die Datei ist gerade woanders geöffnet und gesperrt.", "The file is currently open and locked elsewhere.")
        case 0xC000_0056: return tr("Die Datei wird gerade gelöscht.", "The file is currently being deleted.")
        case 0xC000_007F, 0xC000_0044: return tr("Auf dem Server ist kein Platz mehr frei (oder das Kontingent des Benutzers ist erschöpft).", "There is no space left on the server (or the user's quota is used up).")
        case 0xC000_0101: return tr("Der Ordner ist nicht leer.", "The folder is not empty.")
        case 0xC000_0121: return tr("Das lässt sich nicht löschen – vermutlich ist es schreibgeschützt.", "This cannot be deleted – it is probably write-protected.")
        case 0xC000_00A2: return tr("Die Freigabe ist schreibgeschützt.", "The share is write-protected.")
        case 0xC000_00BA: return tr("Das ist auf dem Server ein Ordner, keine Datei.", "On the server this is a folder, not a file.")
        case 0xC000_0103: return tr("Das ist auf dem Server kein Ordner.", "On the server this is not a folder.")
        case 0xC000_00CC: return tr("Die Freigabe gibt es auf dem Server nicht.", "The share does not exist on the server.")
        case 0xC000_006D: return tr("Anmeldung abgelehnt – Benutzer oder Kennwort stimmt nicht.", "Login rejected – user or password is incorrect.")
        case 0xC000_00BB, 0xC000_0002, 0xC000_0010, 0xC000_000D: return tr("Der Server unterstützt diesen Vorgang nicht.", "The server does not support this operation.")
        case 0xC000_00B5: return tr("Der Server hat zu lange gebraucht.", "The server took too long.")
        case 0xC000_0427: return tr("Das lässt das Dateisystem des Servers nicht zu (zum Beispiel eine zu große Datei).", "The server's file system does not allow this (for example a file that is too large).")
        default:
            if sessionGone(status) { return lost }
            return tr("Der Server meldet einen Fehler (\(hex(status))).", "The server reports an error (\(hex(status))).")
        }
    }

    private static func hex(_ status: UInt32) -> String {
        "0x" + String(status, radix: 16, uppercase: true)
    }

    /// The server no longer knows this sign-in or this share: a fresh connection helps.
    static func sessionGone(_ status: UInt32) -> Bool {
        // network name deleted, user session deleted, session expired,
        // connection disconnected / reset / invalid / aborted, file closed.
        [0xC000_00C9, 0xC000_0203, 0xC000_035C, 0xC000_020C, 0xC000_020D, 0xC000_023A, 0xC000_0241, 0xC000_0128].contains(status)
    }

    /// The connection is gone (as opposed to: the server said no). Asking again
    /// on a fresh connection can help.
    static func isConnectionLoss(_ error: Error) -> Bool {
        if let e = error as? RemoteFailure { return e == .closed || e == .lost }
        if let e = error as? SMBFailure {
            if case .status(let s) = e { return sessionGone(s) }
            return e == .timeout
        }
        return false
    }

    /// The connection stands and the server refused this one request. (Not
    /// reaching the server or not getting signed in is not that.)
    static func saidNo(_ error: Error) -> Bool {
        if isConnectionLoss(error) { return false }
        if let e = error as? SMBFailure {
            switch e {
            case .unreachable, .timeout, .smb1Only, .signIn, .account, .guestSigning: return false
            default: return true
            }
        }
        return explain(error) != nil
    }
}

/// What the library reports, taken apart. Its errors are POSIX errors: the
/// number is a rough translation of the server's answer; the answer itself
/// (an NTSTATUS value) comes along in `userInfo`, and the text says what the
/// library was doing ("Session setup failed with (0xc000006d) STATUS_LOGON_FAILURE").
private struct SMBFault {
    var code: POSIXErrorCode?
    /// The server's answer (an NTSTATUS value), if the text names one.
    var status: UInt32?
    var text: String

    init(_ error: Error) {
        let ns = error as NSError
        text = ns.localizedDescription
        if let e = error as? POSIXError {
            code = e.code
        } else if ns.domain == NSPOSIXErrorDomain {
            code = POSIXErrorCode(rawValue: Int32(truncatingIfNeeded: ns.code))
        }
        if let attached = (ns.userInfo[POSIXError.smb2StatusKey] as? NSNumber)?.uint32Value, attached >> 30 >= 2 {
            status = attached
        } else {
            status = Self.status(in: text)
        }
    }

    /// "(0xc0000034)" or "Error 0xC0000034" – or the status by its name.
    private static func status(in text: String) -> UInt32? {
        var rest = Substring(text)
        while let at = rest.range(of: "0x", options: .caseInsensitive) {
            let digits = rest[at.upperBound...].prefix { $0.isHexDigit }
            if digits.count == 8, let value = UInt32(digits, radix: 16), value >> 30 >= 2 { return value }
            rest = rest[at.upperBound...]
        }
        for (name, value) in names where text.contains(name) { return value }
        return nil
    }

    /// The answers libsmb2 sometimes gives by name only.
    private static let names: [(String, UInt32)] = [
        ("STATUS_OBJECT_NAME_NOT_FOUND", 0xC000_0034), ("STATUS_OBJECT_PATH_NOT_FOUND", 0xC000_003A),
        ("STATUS_NO_SUCH_FILE", 0xC000_000F), ("STATUS_OBJECT_NAME_COLLISION", 0xC000_0035),
        ("STATUS_OBJECT_NAME_INVALID", 0xC000_0033), ("STATUS_ACCESS_DENIED", 0xC000_0022),
        ("STATUS_SHARING_VIOLATION", 0xC000_0043), ("STATUS_DISK_FULL", 0xC000_007F),
        ("STATUS_DIRECTORY_NOT_EMPTY", 0xC000_0101), ("STATUS_FILE_IS_A_DIRECTORY", 0xC000_00BA),
        ("STATUS_NOT_A_DIRECTORY", 0xC000_0103), ("STATUS_MEDIA_WRITE_PROTECTED", 0xC000_00A2),
        ("STATUS_BAD_NETWORK_NAME", 0xC000_00CC), ("STATUS_LOGON_FAILURE", 0xC000_006D),
    ]

    /// Where the text names no answer: the one the number most likely stands for.
    var likelyStatus: UInt32? {
        if let status { return status }
        switch code {
        case .ENOENT: return 0xC000_0034
        case .EACCES: return 0xC000_0022
        case .EEXIST: return 0xC000_0035
        case .ENOTEMPTY: return 0xC000_0101
        case .ENOSPC: return 0xC000_007F
        case .EDQUOT: return 0xC000_0044
        case .ENOTDIR: return 0xC000_0103
        case .EISDIR: return 0xC000_00BA
        case .EROFS: return 0xC000_00A2
        case .ETXTBSY: return 0xC000_0043
        case .EDEADLK: return 0xC000_0054
        default: return nil
        }
    }

    var isTimeout: Bool { code == .ETIMEDOUT && status == nil || status == 0xC000_00B5 }

    /// The line is dead: the socket failed, or the library has let go of it.
    var isLoss: Bool {
        if let status { return SMBText.sessionGone(status) }
        switch code {
        case .ENOTCONN, .ECONNRESET, .EPIPE, .ENETRESET, .ECONNABORTED, .ENETDOWN, .ENETUNREACH, .EHOSTDOWN, .EHOSTUNREACH, .ENODATA, .EBADF:
            return true
        default:
            break
        }
        let words = text.lowercased()
        return ["socket", "pollhup", "pollerr", "not connected", "remote closed", "disconnected"].contains { words.contains($0) }
    }

    /// What a file operation's error is passed on as.
    static func translate(_ error: Error) -> Error {
        if error is CancellationError || error is RemoteFailure || error is SMBFailure { return error }
        let fault = SMBFault(error)
        if fault.isTimeout { return SMBFailure.timeout }
        if fault.isLoss { return RemoteFailure.lost }
        if let status = fault.likelyStatus { return SMBFailure.status(status) }
        return SMBFailure.other(fault.text)
    }

    /// What an error of connecting, signing in and opening `share` is passed on
    /// as. The library does all three in one go; its text says how far it got.
    static func translateSignIn(_ error: Error, share: String?) -> Error {
        if error is CancellationError || error is RemoteFailure || error is SMBFailure { return error }
        let fault = SMBFault(error)
        let words = fault.text.lowercased()
        if words.contains("session key is not available") { return SMBFailure.guestSigning }
        if let status = fault.status {
            // Answers that mean the same wherever they come.
            switch status {
            case 0xC000_006D: return SMBFailure.signIn
            case 0xC000_0072, 0xC000_0234, 0xC000_0071, 0xC000_0224, 0xC000_0193, 0xC000_006E, 0xC000_006F, 0xC000_0070, 0xC000_015B:
                return SMBFailure.account(status)
            case 0xC000_00CC: if let share { return SMBFailure.shareNotFound(share) }
            default: break
            }
            // The others depend on how far the library got.
            if words.contains("session setup failed") { return SMBFailure.account(status) }
            if words.contains("tree connect failed"), let share {
                switch status {
                case 0xC000_003A, 0xC000_0034, 0xC000_000F: return SMBFailure.shareNotFound(share)
                case 0xC000_0022: return SMBFailure.shareDenied(share)
                default: break
                }
            }
            return SMBFailure.status(status)
        }
        if words.contains("session setup failed") { return SMBFailure.signIn }
        if fault.isTimeout { return SMBFailure.timeout }
        if words.contains("resolv") || words.contains("invalid address") || words.contains("nodename") {
            return SMBFailure.unreachable(.unknownName)
        }
        // Why the socket could not connect: the system's number, as the error's
        // own or in its text ("Socket connect failed with 61").
        let connecting = words.contains("connect failed") || words.contains("while connecting")
        let number = connecting ? fault.text.split(whereSeparator: { !$0.isNumber }).compactMap { Int32($0) }.last : nil
        switch number.flatMap(POSIXErrorCode.init(rawValue:)) ?? fault.code {
        case .ECONNREFUSED: return SMBFailure.unreachable(.refused)
        case .ENETDOWN, .ENETUNREACH, .EHOSTDOWN, .EHOSTUNREACH: return SMBFailure.unreachable(.noRoute)
        case .ETIMEDOUT: return SMBFailure.timeout
        default: if connecting { return SMBFailure.unreachable(.other(fault.text)) }
        }
        // Connected, asked for SMB 2/3 – and the line went dead without an answer.
        if fault.isLoss { return SMBFailure.smb1Only }
        return SMBFailure.other(fault.text)
    }
}

/// One signed-in connection to a server's file shares. Every share that is
/// browsed gets a line of its own, and so does every transfer: browsing goes on
/// while a file is on its way, and a transfer that stalls holds up nothing else.
actor SMBConnection {
    private let login: SMBLogin
    private let start: String
    private let patience: SMBPatience

    /// Which reading of the user name the server took (see `SMBAccount`).
    private var reading: Int?
    /// The lines folders are browsed over, by share (in small letters).
    private var lines: [String: SMB2Manager] = [:]
    private var opening: [String: Task<SMB2Manager, Error>] = [:]
    /// The shares, as listed when signing in without one: the first look at
    /// "/" needs no second round.
    private var listed: [RemoteEntry]?
    /// How to stop each transfer under way.
    private var halts: [UUID: OSAllocatedUnfairLock<Bool>] = [:]
    private var closed = false
    private var lost = false

    private init(login: SMBLogin, start: String, patience: SMBPatience) {
        self.login = login
        self.start = Self.clean(start)
        self.patience = patience
    }

    /// Signs in. `start` is the share to begin in, with a folder in it if
    /// wanted ("Freigabe" or "Freigabe/Ordner", slashes either way); empty for
    /// the list of the server's shares. A wrong password, a server that speaks
    /// no SMB 2 and a share that is not there are found out here.
    static func connect(_ login: SMBLogin, start: String = "", patience: SMBPatience = SMBPatience()) async throws -> SMBConnection {
        let connection = SMBConnection(login: login, start: start, patience: patience)
        do {
            try await connection.begin()
        } catch {
            await connection.close()
            throw error
        }
        return connection
    }

    private func begin() async throws {
        if let (share, _) = Self.split(start) {
            _ = try await line(share)
        } else {
            // No share named: asking for the list is what signs in.
            listed = try await shares()
        }
    }

    var isConnected: Bool { !closed && !lost }

    /// Nothing can be started on a connection that is closed or gone.
    private func alive() throws {
        if closed { throw RemoteFailure.closed }
        if lost { throw RemoteFailure.lost }
    }

    /// Closes the connection and with it everything running over it. A
    /// transfer stops at its next piece.
    func close() async {
        if closed { return }
        closed = true
        for (_, halt) in halts { halt.withLock { $0 = true } }
        for (_, line) in lines { Self.retire(line) }
        lines.removeAll()
    }

    /// Lets go of a line: the goodbye is said on the library's own queue, so
    /// nobody here waits for a server that may no longer answer.
    /// "Gracefully": only once no request is under way on it any more – the
    /// library frees what such a request still works with.
    private static func retire(_ line: SMB2Manager) {
        line.disconnectShare(gracefully: true, completionHandler: nil)
    }

    // MARK: Signing in

    private static func manager(_ login: SMBLogin, user: String, domain: String, timeout: Double) throws -> SMB2Manager {
        var address = URLComponents()
        address.scheme = "smb"
        address.host = login.host
        if login.port != 445 { address.port = login.port }
        guard (1...65535).contains(login.port), !login.host.isEmpty, let url = address.url,
              let manager = SMB2Manager(url: url, domain: domain, credential: URLCredential(user: user, password: login.password, persistence: .none))
        else { throw SMBFailure.unreachable(.unknownName) }
        manager.timeout = timeout
        return manager
    }

    /// A fresh line on which `work` went through – tried with each reading of
    /// the user name until the server takes one. `work` is what signs in:
    /// opening a share, or asking for the list of shares.
    private func signedIn<T: Sendable>(share: String?, _ work: @Sendable (SMB2Manager) async throws -> T) async throws -> (SMB2Manager, T) {
        let readings = SMBAccount.readings(login.user)
        let order = reading.map { [$0] } ?? Array(readings.indices)
        var refusal: Error = SMBFailure.signIn
        for i in order {
            let manager = try Self.manager(login, user: readings[i].user, domain: readings[i].domain, timeout: patience.signIn)
            do {
                let value = try await work(manager)
                reading = i
                return (manager, value)
            } catch {
                Self.retire(manager)
                let failure = SMBFault.translateSignIn(error, share: share)
                // Refused under this reading of the name: the next one, if any.
                guard let e = failure as? SMBFailure, e == .signIn else { throw failure }
                refusal = failure
            }
        }
        throw refusal
    }

    /// The line `share` is browsed over, signed in and in that share.
    private func line(_ share: String) async throws -> SMB2Manager {
        try alive()
        let key = share.lowercased()
        if let line = lines[key] { return line }
        if let task = opening[key] { return try await task.value }
        let task = Task { () throws -> SMB2Manager in
            try await self.signedIn(share: share) { try await $0.connectShare(name: share) }.0
        }
        opening[key] = task
        let line: SMB2Manager
        do {
            line = try await task.value
            opening[key] = nil
        } catch {
            opening[key] = nil
            throw seen(error, share)
        }
        if closed {
            Self.retire(line)
            throw RemoteFailure.closed
        }
        line.timeout = patience.answer
        lines[key] = line
        return line
    }

    /// Runs one request on the line of `share`.
    private func browse<T: Sendable>(_ share: String, _ work: @Sendable (SMB2Manager) async throws -> T) async throws -> T {
        let line = try await line(share)
        do {
            return try await work(line)
        } catch {
            throw seen(SMBFault.translate(error), share)
        }
    }

    /// Looks at an error on its way out: a dead line marks the connection as
    /// gone, so the browser signs in again.
    private func seen(_ error: Error, _ share: String) -> Error {
        guard SMBText.isConnectionLoss(error) else { return error }
        if closed { return RemoteFailure.closed }
        if let line = lines.removeValue(forKey: share.lowercased()) { Self.retire(line) }
        lost = true
        return error
    }

    // MARK: Browsing

    /// The folder to start in: the share (and folder) given when connecting, or
    /// the list of shares.
    func home() async throws -> String {
        try alive()
        return start
    }

    /// The full path behind `path`: "." and ".." taken out, slashes either way.
    func resolve(_ path: String) async throws -> String {
        try alive()
        return Self.clean(path)
    }

    /// The folder's entries, folders first; for "/" the server's shares.
    func list(_ folder: String) async throws -> [RemoteEntry] {
        let folder = Self.clean(folder)
        guard let (share, inner) = Self.split(folder) else {
            if let first = listed {
                listed = nil
                return first
            }
            return try await shares()
        }
        return try await browse(share) { try await Self.entries($0, inner, folder) }
    }

    /// The shares a user can open: no printers, no pipes, none of the hidden
    /// and administrative ones ("C$", "IPC$").
    private func shares() async throws -> [RemoteEntry] {
        try alive()
        do {
            // The library signs in for this on a line of its own and lets go of it.
            let (manager, found) = try await signedIn(share: nil) { try await $0.listShares(enumerateHidden: false) }
            Self.retire(manager)
            let names = found.map(\.name).filter { !$0.isEmpty && !$0.hasSuffix("$") }
            return RemoteEntry.sorted(names.map { RemoteEntry(name: $0, path: "/" + $0, isDirectory: true) })
        } catch let e as SMBFailure {
            switch e {
            // Signed in (or not even that) – for these the list is not what failed.
            case .unreachable, .timeout, .smb1Only, .signIn, .account, .guestSigning: throw e
            case .status(let s) where SMBText.sessionGone(s): throw RemoteFailure.lost
            default: throw SMBFailure.noShareList(SMBText.explain(e) ?? "")
            }
        }
    }

    /// What is at `path`, or `nil` if nothing is.
    func stat(_ path: String) async throws -> RemoteEntry? {
        let path = Self.clean(path)
        guard let (share, inner) = Self.split(path) else { return RemoteEntry(name: "/", path: "/", isDirectory: true) }
        if inner.isEmpty {
            do {
                _ = try await line(share)
            } catch SMBFailure.shareNotFound {
                return nil
            } catch SMBFailure.shareDenied {
                // There, but not for this user.
            }
            return RemoteEntry(name: share, path: path, isDirectory: true)
        }
        return try await browse(share) { try await Self.stat($0, inner, path) }
    }

    func exists(_ path: String) async throws -> Bool {
        try await stat(path) != nil
    }

    func makeFolder(_ path: String) async throws {
        let path = Self.clean(path)
        guard let (share, inner) = Self.split(path), !inner.isEmpty else { throw SMBFailure.shareLevel }
        let name = RemotePath.name(path)
        guard Self.isValidName(name) else { throw SMBFailure.badName(name) }
        if try await exists(path) { throw RemoteFailure.exists(name) }
        try await browse(share) { try await $0.createDirectory(atPath: inner) }
    }

    /// Renames or moves within a share; never onto something that is already there.
    func rename(_ old: String, to new: String) async throws {
        let old = Self.clean(old), new = Self.clean(new)
        guard let (share, from) = Self.split(old), let (other, to) = Self.split(new), !from.isEmpty, !to.isEmpty else { throw SMBFailure.shareLevel }
        guard share.lowercased() == other.lowercased() else {
            throw RemoteFailure.local(tr("Von einer Freigabe in eine andere lässt sich hier nichts verschieben.", "Nothing can be moved from one share to another here."))
        }
        let name = RemotePath.name(new)
        guard Self.isValidName(name) else { throw SMBFailure.badName(name) }
        // Only a change of capitals: a share doesn't tell them apart, the
        // "other" name is the file itself.
        if old.lowercased() != new.lowercased(), try await exists(new) {
            throw RemoteFailure.exists(name)
        }
        try await browse(share) { try await $0.moveItem(atPath: from, toPath: to) }
    }

    func removeFile(_ path: String) async throws {
        let path = Self.clean(path)
        guard let (share, inner) = Self.split(path), !inner.isEmpty else { throw SMBFailure.shareLevel }
        try await browse(share) { try await $0.removeFile(atPath: inner) }
    }

    /// Deletes a folder – an empty one only. The request used never takes
    /// what is in a folder with it; but a server need not say no either (Samba
    /// answers "done" and leaves the folder where it is). So the folder is
    /// looked into first, and looked for afterwards.
    func removeFolder(_ path: String) async throws {
        let path = Self.clean(path)
        guard let (share, inner) = Self.split(path), !inner.isEmpty else { throw SMBFailure.shareLevel }
        try await browse(share) { line in
            guard try await Self.entries(line, inner, path).isEmpty else { throw SMBFailure.status(0xC000_0101) }
            try await line.removeDirectory(atPath: inner, recursive: false)
            if try await Self.look(line, inner, path) != nil { throw SMBFailure.status(0xC000_0101) }
        }
    }

    /// The first of "name", "name 2", "name 3" … that is still free in `folder`.
    func freeName(for name: String, in folder: String) async throws -> String {
        if try await !exists(RemotePath.join(folder, name)) { return name }
        for n in 2...999 {
            let candidate = RemotePath.numbered(name, n)
            if try await !exists(RemotePath.join(folder, candidate)) { return candidate }
        }
        throw RemoteFailure.exists(name)
    }

    // MARK: Transfers

    typealias Progress = RemoteProgress

    /// Fetches a file into `local`, piece by piece. Returns the number of bytes.
    /// A cancelled or failed download leaves no half file behind.
    @discardableResult
    func download(_ remote: String, to local: URL, progress: @escaping Progress = { _, _ in }) async throws -> UInt64 {
        let remote = Self.clean(remote)
        guard let (share, inner) = Self.split(remote), !inner.isEmpty else { throw SMBFailure.shareLevel }
        let (id, line, halt) = try await transferLine(share)
        defer {
            halts[id] = nil
            Self.retire(line)
        }
        do {
            return try await Self.pull(line, inner, local, halt, progress)
        } catch {
            try? FileManager.default.removeItem(at: local)
            throw failure(error)
        }
    }

    /// Sends the file at `local` to `remote`, piece by piece. Returns the number
    /// of bytes. It is written beside the final name and renamed when complete,
    /// so nothing half-done ever carries that name. With `replace` a file already
    /// there is replaced – only once the new one has arrived in full. Without
    /// `replace` an existing name is an error.
    @discardableResult
    func upload(from local: URL, to remote: String, replace: Bool, progress: @escaping Progress = { _, _ in }) async throws -> UInt64 {
        var remote = Self.clean(remote)
        guard let (share, _) = Self.split(remote), remote != "/" + share else { throw SMBFailure.shareLevel }
        // The server keeps names in the composed form ("ä" as one character);
        // a name from this device can come in the other one.
        let name = RemotePath.name(remote).precomposedStringWithCanonicalMapping
        guard Self.isValidName(name) else { throw SMBFailure.badName(name) }
        remote = RemotePath.join(RemotePath.parent(remote), name)
        guard let (_, inner) = Self.split(remote) else { throw SMBFailure.shareLevel }
        let (id, line, halt) = try await transferLine(share)
        defer {
            halts[id] = nil
            Self.retire(line)
        }
        do {
            return try await Self.push(line, local, inner, replace, halt, progress)
        } catch let left as Leftover {
            // The half file could not be removed over the line it was written
            // on (that line is dead): once more over a fresh one, without
            // making anyone wait for it.
            let login = self.login, patience = self.patience, reading = self.reading
            Task.detached { await Self.sweep(login, reading, share, left.part, patience) }
            throw failure(left.error)
        } catch {
            throw failure(error)
        }
    }

    /// A line of its own for one transfer, signed in and in `share`, and the
    /// switch that stops the transfer.
    private func transferLine(_ share: String) async throws -> (UUID, SMB2Manager, OSAllocatedUnfairLock<Bool>) {
        try alive()
        let line = try await signedIn(share: share) { try await $0.connectShare(name: share) }.0
        if closed {
            Self.retire(line)
            throw RemoteFailure.closed
        }
        line.timeout = patience.piece
        let id = UUID()
        let halt = OSAllocatedUnfairLock(initialState: false)
        halts[id] = halt
        return (id, line, halt)
    }

    /// What a failed transfer is reported as.
    private func failure(_ error: Error) -> Error {
        if Task.isCancelled { return CancellationError() }
        if error is Halted { return closed ? RemoteFailure.closed : CancellationError() }
        let error = SMBFault.translate(error)
        if closed, SMBText.isConnectionLoss(error) { return RemoteFailure.closed }
        return error
    }

    // MARK: The work itself (not on the actor: browsing must not wait for it)

    /// A transfer was stopped by its switch.
    private struct Halted: Error {}

    /// An upload failed and its half file is still on the server.
    private struct Leftover: Error {
        let part: String
        let error: Error
    }

    /// Carries a transfer's progress from the library's queue to the caller:
    /// at most ten times a second, in order, the last value last.
    private struct Meter: Sendable {
        private struct State {
            var done: UInt64 = 0
            /// Long enough ago that the first piece is told at once: with
            /// pieces of several megabytes there may not be many.
            var told = ContinuousClock.now.advanced(by: .seconds(-1))
        }

        private let state = OSAllocatedUnfairLock(initialState: State())
        private let halt: OSAllocatedUnfairLock<Bool>
        private let feed: AsyncStream<UInt64>.Continuation
        private let reporter: Task<Void, Never>

        init(total: UInt64?, halt: OSAllocatedUnfairLock<Bool>, progress: @escaping Progress) {
            let (stream, feed) = AsyncStream<UInt64>.makeStream(bufferingPolicy: .bufferingNewest(1))
            self.halt = halt
            self.feed = feed
            reporter = Task {
                for await done in stream { await progress(done, total) }
            }
        }

        /// Called by the library after every piece. `false` stops the transfer.
        func note(_ bytes: Int64) -> Bool {
            let now = ContinuousClock.now
            let tell = state.withLock { s -> Bool in
                s.done = UInt64(max(0, bytes))
                guard now - s.told > .milliseconds(100) else { return false }
                s.told = now
                return true
            }
            if tell { feed.yield(UInt64(max(0, bytes))) }
            return !halt.withLock { $0 }
        }

        func stop() { halt.withLock { $0 = true } }

        /// Waits until everything noted has been passed on. Returns the bytes
        /// done and whether the transfer was stopped.
        func finish() async -> (done: UInt64, halted: Bool) {
            feed.finish()
            await reporter.value
            return (state.withLock { $0.done }, halt.withLock { $0 })
        }
    }

    private static func entries(_ line: SMB2Manager, _ inner: String, _ folder: String) async throws -> [RemoteEntry] {
        var out: [RemoteEntry] = []
        for item in try await line.contentsOfDirectory(atPath: inner) {
            guard let name = item[.nameKey] as? String, name != ".", name != ".." else { continue }
            out.append(entry(RemotePath.join(folder, name), item))
        }
        return RemoteEntry.sorted(out)
    }

    private static func stat(_ line: SMB2Manager, _ inner: String, _ path: String) async throws -> RemoteEntry? {
        if let found = try await look(line, inner, path) { return found }
        // A name from this device may be spelled the decomposed way. (Compared
        // byte by byte: to Swift the two spellings are the same string.)
        let composed = inner.precomposedStringWithCanonicalMapping
        if !composed.utf8.elementsEqual(inner.utf8) { return try await look(line, composed, path) }
        return nil
    }

    private static func look(_ line: SMB2Manager, _ inner: String, _ path: String) async throws -> RemoteEntry? {
        do {
            return entry(path, try await line.attributesOfItem(atPath: inner))
        } catch {
            guard case SMBFailure.status(let status) = SMBFault.translate(error) else { throw error }
            switch status {
            case 0xC000_0034, 0xC000_003A, 0xC000_000F, 0xC000_0033, 0xC000_0039: return nil // nothing there (or no such name possible)
            case 0xC000_0043: return RemoteEntry(name: RemotePath.name(path), path: path) // there, but locked by someone
            default: throw error
            }
        }
    }

    /// Kind, size and date from what the library tells about an entry.
    private static func entry(_ path: String, _ facts: [URLResourceKey: Any]) -> RemoteEntry {
        var e = RemoteEntry(name: RemotePath.name(path), path: path)
        e.isDirectory = (facts[.isDirectoryKey] as? NSNumber)?.boolValue ?? false
        e.isLink = (facts[.isSymbolicLinkKey] as? NSNumber)?.boolValue ?? false
        e.size = e.isDirectory ? nil : (facts[.fileSizeKey] as? NSNumber)?.uint64Value
        // "No time" comes as the year 1601 (or 1970).
        if let written = facts[.contentModificationDateKey] as? Date, written.timeIntervalSince1970 > 0 { e.modified = written }
        return e
    }

    private static func pull(_ line: SMB2Manager, _ inner: String, _ local: URL, _ halt: OSAllocatedUnfairLock<Bool>, _ progress: @escaping Progress) async throws -> UInt64 {
        let facts = try await line.attributesOfItem(atPath: inner)
        if (facts[.isDirectoryKey] as? NSNumber)?.boolValue == true { throw SMBFailure.status(0xC000_00BA) }
        let total = (facts[.fileSizeKey] as? NSNumber)?.uint64Value
        do {
            try FileManager.default.createDirectory(at: local.deletingLastPathComponent(), withIntermediateDirectories: true)
            guard FileManager.default.createFile(atPath: local.path, contents: nil) else {
                throw CocoaError(.fileWriteUnknown)
            }
        } catch {
            throw RemoteFailure.local(tr("Die Datei ließ sich auf diesem Gerät nicht anlegen: \(error.localizedDescription)", "The file could not be created on this device: \(error.localizedDescription)"))
        }
        await progress(0, total)
        let meter = Meter(total: total, halt: halt, progress: progress)
        do {
            // Stopping means: at the next piece. The library knows no other way.
            try await withTaskCancellationHandler {
                try await line.downloadItem(atPath: inner, to: local) { bytes, _ in meter.note(bytes) }
            } onCancel: {
                meter.stop()
            }
        } catch {
            _ = await meter.finish()
            // The server's answer first; what is left went wrong on this side.
            let translated = SMBFault.translate(error)
            if case SMBFailure.other(let text) = translated {
                throw RemoteFailure.local(tr("Die Datei ließ sich auf diesem Gerät nicht schreiben – ist der Speicher voll? (\(text))", "The file could not be written on this device – is the storage full? (\(text))"))
            }
            throw translated
        }
        let (done, halted) = await meter.finish()
        // A stopped download ends without an error – and without the rest.
        if halted { throw Halted() }
        await progress(done, total)
        return done
    }

    private static func push(_ line: SMB2Manager, _ local: URL, _ inner: String, _ replace: Bool, _ halt: OSAllocatedUnfairLock<Bool>, _ progress: @escaping Progress) async throws -> UInt64 {
        let name = inner.split(separator: "/").last.map(String.init) ?? inner
        let folder = inner.split(separator: "/").dropLast().joined(separator: "/")
        let old = try await stat(line, inner, "/" + inner)
        if let old {
            if old.isDirectory { throw RemoteFailure.isFolder(name) }
            if !replace { throw RemoteFailure.exists(name) }
        }
        do {
            // Asked here, for an answer in plain words; the library reads the file itself.
            try FileHandle(forReadingFrom: local).close()
        } catch {
            throw RemoteFailure.local(tr("„\(local.lastPathComponent)“ ließ sich auf diesem Gerät nicht lesen: \(error.localizedDescription)", "“\(local.lastPathComponent)” could not be read on this device: \(error.localizedDescription)"))
        }
        let total = (try? local.resourceValues(forKeys: [.fileSizeKey]))?.fileSize.map { UInt64($0) }

        // Written beside the final name first: a broken or cancelled upload then
        // neither leaves half a file under that name nor costs the one it replaces.
        // (The library creates the file and refuses if the name is taken.)
        let part = (folder.isEmpty ? "" : folder + "/") + RemotePath.partName(name)
        await progress(0, total)
        let meter = Meter(total: total, halt: halt, progress: progress)
        let done: UInt64
        do {
            do {
                try await withTaskCancellationHandler {
                    try await line.uploadItem(at: local, toPath: part) { bytes in meter.note(bytes) }
                } onCancel: {
                    meter.stop()
                }
            } catch {
                _ = await meter.finish()
                throw error
            }
            let state = await meter.finish()
            // A stopped upload ends without an error – and without the rest.
            if state.halted { throw Halted() }
            done = state.done
            await progress(done, total)
        } catch {
            let cause = error
            do {
                try await line.removeFile(atPath: part)
            } catch {
                // Nothing there to remove (the upload never got to create it) is fine.
                if case SMBFailure.status(let s) = SMBFault.translate(error), [0xC000_0034, 0xC000_003A, 0xC000_000F].contains(s) { throw cause }
                throw Leftover(part: part, error: cause)
            }
            throw cause
        }
        guard old != nil else {
            do {
                try await line.moveItem(atPath: part, toPath: inner)
            } catch {
                let translated = SMBFault.translate(error)
                if SMBText.isConnectionLoss(translated) { throw translated }
                throw RemoteFailure.leftAs(RemotePath.name(part))
            }
            return done
        }
        // Replacing: the server puts the new file in place of the old one in one step
        // (rename with ReplaceIfExists). The old file is never deleted beforehand, so
        // whatever goes wrong here, it is still there – and the upload is taken away
        // again (over a fresh line, if this one is gone).
        do {
            try await line.replaceItem(atPath: part, toPath: inner)
        } catch {
            let translated = SMBFault.translate(error)
            let cause: Error = SMBText.isConnectionLoss(translated) ? translated : RemoteFailure.notReplaced(name)
            do {
                try await line.removeFile(atPath: part)
            } catch {
                throw Leftover(part: part, error: cause)
            }
            throw cause
        }
        return done
    }

    /// Removes what a cut-off upload left behind, over a line of its own.
    /// Best effort: if the server is gone, so be it.
    private static func sweep(_ login: SMBLogin, _ reading: Int?, _ share: String, _ part: String, _ patience: SMBPatience) async {
        let readings = SMBAccount.readings(login.user)
        let who = readings[min(reading ?? 0, readings.count - 1)]
        guard let line = try? manager(login, user: who.user, domain: who.domain, timeout: min(10, patience.signIn)) else { return }
        defer { retire(line) }
        guard (try? await line.connectShare(name: share)) != nil else { return }
        try? await line.removeFile(atPath: part)
    }

    // MARK: Paths and names

    /// "/Freigabe/ordner/datei" → the share and the path inside it ("" for the
    /// share itself); `nil` for "/", the list of shares.
    static func split(_ path: String) -> (share: String, inner: String)? {
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        guard let share = parts.first else { return nil }
        return (String(share), parts.dropFirst().joined(separator: "/"))
    }

    /// A path as it is used in here: from the root, "/" between the steps
    /// (backslashes are taken as the same), no "." and "..".
    static func clean(_ path: String) -> String {
        var steps: [Substring] = []
        for step in path.split(whereSeparator: { $0 == "/" || $0 == "\\" }) {
            let s = step.trimmingCharacters(in: .whitespaces)
            if s == "." || s.isEmpty { continue }
            if s == ".." {
                if !steps.isEmpty { steps.removeLast() }
                continue
            }
            steps.append(step)
        }
        return "/" + steps.joined(separator: "/")
    }

    /// A name a file or folder on a share can have.
    static func isValidName(_ name: String) -> Bool {
        RemotePath.isValidName(name) && !name.unicodeScalars.contains { $0.value < 32 || "\\/:*?\"<>|".unicodeScalars.contains($0) }
    }
}

// The file browser works on any `RemoteFiles`; this is what it asks about errors.
extension SMBConnection: RemoteFiles {
    static func explain(_ error: Error) -> String? { SMBText.explain(error) }

    static func isConnectionLoss(_ error: Error) -> Bool { SMBText.isConnectionLoss(error) }

    static func saidNo(_ error: Error) -> Bool { SMBText.saidNo(error) }

    static func isFolderNotEmpty(_ error: Error) -> Bool {
        (error as? SMBFailure) == .status(0xC000_0101)
    }

    static func isSignInRefused(_ error: Error) -> Bool {
        (error as? SMBFailure) == .signIn
    }
}
