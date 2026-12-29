import CommonCrypto
import CryptoKit
import Foundation
import Security
#if canImport(RDKern)
import RDKern
#endif

// Passwords from Vaultwarden: the protocol. Signs in with e-mail and master password,
// takes the encrypted entries (/api/sync) and opens them here – the same as
// src/vaultwarden.rs in the Windows/Mac app. When it is asked for is in Tresor.swift.

enum Vaultwarden {
    // MARK: Keys

    enum Key: Sendable, Equatable {
        /// An AES key and the key of the check sum.
        case pair(enc: Data, mac: Data)
        /// The one key of newer accounts and entries (Cose.swift).
        case cose(Cose.Key)

        init?(_ d: Data?) {
            guard let d else { return nil }
            if d.count == 64 {
                self = .pair(enc: Data(d.prefix(32)), mac: Data(d.suffix(32)))
            } else {
                guard let k = Cose.Key(d) else { return nil }
                self = .cose(k)
            }
        }
    }

    /// How the master key is made of the master password; the server says it per account.
    enum Kdf: Equatable, Sendable {
        case pbkdf2(rounds: Int)
        case argon2id(rounds: Int, mib: Int, lanes: Int)

        /// Less work than is usual today: under 100,000 rounds, or for Argon2 under 16 MiB
        /// (under 46 MiB with a single round).
        var weak: Bool {
            switch self {
            case .pbkdf2(let rounds): return rounds < 100_000
            case .argon2id(let rounds, let mib, _): return rounds < 2 ? mib < 46 : mib < 16
            }
        }

        /// A server could otherwise ask for a key made in one round, or for all memory.
        /// `weakOk`: the person has allowed a weakly protected vault in the settings.
        init(_ v: Any?, weakOk: Bool) throws {
            func n(_ k: String, _ standard: Int) -> Int { (get(v, k) as? Int) ?? standard }
            let bad = Trouble(tr("Der Server nennt unzulässige Werte für den Schlüssel.", "The server names inadmissible values for the key."))
            switch n("kdf", 0) {
            case 0:
                let rounds = n("kdfIterations", 600_000)
                guard (5_000...10_000_000).contains(rounds) else { throw bad }
                self = .pbkdf2(rounds: rounds)
            case 1:
                let (rounds, mib, lanes) = (n("kdfIterations", 3), n("kdfMemory", 64), n("kdfParallelism", 4))
                guard (1...20).contains(rounds), (15...1024).contains(mib), (1...16).contains(lanes) else { throw bad }
                self = .argon2id(rounds: rounds, mib: mib, lanes: lanes)
            default: throw bad
            }
            if weak && !weakOk {
                let how: String
                switch self {
                case .pbkdf2(let rounds): how = tr("PBKDF2 mit \(rounds) Runden", "PBKDF2 with \(rounds) rounds")
                case .argon2id(let rounds, let mib, _): how = tr("Argon2 mit \(mib) MiB, Runden: \(rounds)", "Argon2 with \(mib) MiB, rounds: \(rounds)")
                }
                throw Trouble(tr("Dieser Tresor ist nur schwach geschützt (\(how)). Es wurde nichts angemeldet. Im Web-Tresor unter Kontoeinstellungen › Sicherheit › Schlüssel lässt sich das erhöhen; zulassen unter Einstellungen › Sicherheit und Freigaben.",
                                 "This vault is only weakly protected (\(how)). Nothing was signed in. It can be raised in the web vault under Account settings › Security › Keys; allow it under Settings › Security and sharing."))
            }
        }

        func masterKey(_ password: String, email: String) throws -> Data {
            let mail = Data(email.trimmingCharacters(in: .whitespaces).lowercased().utf8)
            var key: Data?
            switch self {
            case .pbkdf2(let rounds):
                key = Vaultwarden.pbkdf2(Data(password.utf8), salt: mail, rounds: rounds)
            case .argon2id(let rounds, let mib, let lanes):
                #if canImport(RDKern)
                key = Argon2.id(password: Data(password.utf8), salt: Data(SHA256.hash(data: mail)), memoryKiB: UInt32(mib * 1024), rounds: UInt32(rounds), lanes: UInt32(lanes))
                #else
                _ = (rounds, mib, lanes)
                #endif
            }
            guard let key else { throw Trouble(tr("Der Schlüssel ließ sich nicht bilden.", "The key could not be made.")) }
            return key
        }
    }

    static func pbkdf2(_ password: Data, salt: Data, rounds: Int) -> Data? {
        let (p, s) = ([UInt8](password).map { CChar(bitPattern: $0) }, [UInt8](salt))
        var out = [UInt8](repeating: 0, count: 32)
        let status = CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), p, p.count, s, s.count, CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), UInt32(rounds), &out, out.count)
        return Int(status) == kCCSuccess ? Data(out) : nil
    }

    /// What the server gets instead of the master password.
    static func passwordHash(_ master: Data, _ password: String) -> String {
        pbkdf2(master, salt: Data(password.utf8), rounds: 1)?.base64EncodedString() ?? ""
    }

    /// The key that opens the account key.
    static func stretch(_ master: Data) -> Key {
        func one(_ info: String) -> Data {
            HKDF<SHA256>.expand(pseudoRandomKey: SymmetricKey(data: master), info: Data(info.utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
        }
        return .pair(enc: one("enc"), mac: one("mac"))
    }

    /// Opens "2.iv|data|sum" (AES-256-CBC, HMAC-SHA256) or "7.data" (Cose.swift),
    /// whichever the key is for. The older kind without a check sum is not taken: nobody
    /// could tell whether it was changed.
    static func open(_ text: String?, _ key: Key) -> Data? {
        guard let text else { return nil }
        let (enc, mac): (Data, Data)
        switch key {
        case .pair(let e, let m): (enc, mac) = (e, m)
        case .cose(let k):
            guard text.hasPrefix("7."), let d = Data(base64Encoded: String(text.dropFirst(2))) else { return nil }
            return Cose.open(d, k)
        }
        guard text.hasPrefix("2.") else { return nil }
        let parts = text.dropFirst(2).split(separator: "|", omittingEmptySubsequences: false).map { Data(base64Encoded: String($0)) }
        guard parts.count == 3, let iv = parts[0], let data = parts[1], let sum = parts[2], iv.count == 16, !data.isEmpty,
              HMAC<SHA256>.isValidAuthenticationCode(sum, authenticating: iv + data, using: SymmetricKey(data: mac)) else { return nil }
        let (k, i, d) = ([UInt8](enc), [UInt8](iv), [UInt8](data))
        var out = [UInt8](repeating: 0, count: d.count)
        var n = 0
        let status = CCCrypt(CCOperation(kCCDecrypt), CCAlgorithm(kCCAlgorithmAES), CCOptions(kCCOptionPKCS7Padding), k, k.count, i, d, d.count, &out, out.count, &n)
        return Int(status) == kCCSuccess ? Data(out.prefix(n)) : nil
    }

    private static func openText(_ v: Any?, _ key: Key) -> String? {
        open(v as? String, key).flatMap { String(data: $0, encoding: .utf8) }
    }

    /// Opens "4.data" (RSA-OAEP with SHA-1) or "3.data" (SHA-256): an organisation's key.
    private static func openRSA(_ text: String, _ key: SecKey) -> Data? {
        let parts = text.split(separator: ".", maxSplits: 1)
        guard parts.count == 2, let data = Data(base64Encoded: String(parts[1].split(separator: "|").first ?? "")) else { return nil }
        let way: SecKeyAlgorithm
        switch parts[0] {
        case "4": way = .rsaEncryptionOAEPSHA1
        case "3": way = .rsaEncryptionOAEPSHA256
        default: return nil
        }
        return SecKeyCreateDecryptedData(key, way, data as CFData, nil) as Data?
    }

    /// iOS takes an RSA key without the wrapping PKCS #8 puts around it.
    static func rsaKey(pkcs8 der: Data) -> SecKey? {
        var r = DER([UInt8](der))
        guard var outer = r.take(0x30), outer.take(0x02) != nil, outer.take(0x30) != nil, let inner = outer.take(0x04) else { return nil }
        let how: [CFString: Any] = [kSecAttrKeyType: kSecAttrKeyTypeRSA, kSecAttrKeyClass: kSecAttrKeyClassPrivate]
        return SecKeyCreateWithData(Data(inner.bytes) as CFData, how as CFDictionary, nil)
    }

    /// Reads one DER element after the other.
    private struct DER {
        var bytes: ArraySlice<UInt8>
        init(_ b: [UInt8]) { bytes = b[...] }

        mutating func take(_ tag: UInt8) -> DER? {
            guard bytes.count >= 2, bytes.first == tag else { return nil }
            var rest = bytes.dropFirst()
            var n = Int(rest.removeFirst())
            if n >= 0x80 {
                let k = n & 0x7f
                guard (1...4).contains(k), rest.count >= k else { return nil }
                n = rest.prefix(k).reduce(0) { $0 << 8 | Int($1) }
                rest = rest.dropFirst(k)
            }
            guard rest.count >= n else { return nil }
            bytes = rest.dropFirst(n)
            return DER(Array(rest.prefix(n)))
        }
    }

    // MARK: Entries

    /// An entry: its name is open, the rest is opened when it is needed.
    struct Entry: Sendable, Identifiable {
        var id: String
        var name: String
        var user: String
        fileprivate var key: Key
        fileprivate var closed: Closed

        /// The password of a login; otherwise the hidden field that is meant: one of the
        /// usual names, or the only one there is.
        var password: String? {
            let (own, hidden): (String?, [(name: String, value: String)])
            switch closed {
            case .fields(let p, let h): (own, hidden) = (Vaultwarden.openText(p, key), h.map { ($0.name, Vaultwarden.openText($0.closed, key) ?? "") })
            case .whole(let w):
                guard let i = Inside(w, key) else { return nil }
                (own, hidden) = (i.password, i.hidden)
            }
            if let own, !own.isEmpty { return own }
            let usual = ["wert", "value", "kennwort", "passwort", "password", "secret"]
            let field = hidden.first { usual.contains($0.name.trimmingCharacters(in: .whitespaces).lowercased()) } ?? (hidden.count == 1 ? hidden[0] : nil)
            guard let field, !field.value.isEmpty else { return nil }
            return field.value
        }

        /// For the pictures.
        static func demo(_ name: String, _ user: String) -> Entry {
            Entry(id: name, name: name, user: user, key: .pair(enc: Data(), mac: Data()), closed: .fields(password: nil, hidden: []))
        }
    }

    /// What an entry keeps closed, as the server sent it.
    fileprivate enum Closed: Sendable {
        /// The password of a login; the hidden fields, name and closed value.
        case fields(password: String?, hidden: [(name: String, closed: String)])
        /// Newer entries are one closed piece.
        case whole(String)
    }

    /// What is in such a piece, as far as it is needed here.
    fileprivate struct Inside {
        var name: String
        var user = ""
        var password: String?
        var hidden: [(name: String, value: String)] = []

        /// {"format_version", "wrapped_cek", "envelope"}: the entry's key opens the one key
        /// of this piece, and that opens it.
        init?(_ whole: String, _ key: Key) {
            guard let v = try? JSONSerialization.jsonObject(with: Data(whole.utf8)) as? [String: Any], v["format_version"] as? Int == 1,
                  case .cose(let own)? = Key(Vaultwarden.open(v["wrapped_cek"] as? String, key)),
                  let piece = Data(base64Encoded: v["envelope"] as? String ?? ""), let c = Cose.openEntry(piece, own), let n = c["name"].text else { return nil }
            name = n
            let kind = c["typeData"]
            if kind["type"].text == "login" {
                user = kind["username"].text ?? ""
                password = kind["password"].text
            }
            for f in c["fields"].list where f["type"].int == 1 {
                if let value = f["value"].text { hidden.append((f["name"].text ?? "", value)) }
            }
        }
    }

    /// `v[key]`, also where the server still writes the names with a capital first.
    static func get(_ v: Any?, _ key: String) -> Any? {
        guard let d = v as? [String: Any] else { return nil }
        let found = d[key] ?? d[key.prefix(1).uppercased() + key.dropFirst()]
        return found is NSNull ? nil : found
    }

    /// The entries of what /api/sync answered. Those in the bin, and what can't be
    /// opened, are left out.
    static func entries(_ sync: Any?, _ account: Key) -> [Entry] {
        let profile = get(sync, "profile")
        let own = open(get(profile, "privateKey") as? String, account).flatMap { rsaKey(pkcs8: $0) }
        var shared: [String: Key] = [:]
        for o in get(profile, "organizations") as? [Any] ?? [] {
            if let id = get(o, "id") as? String, let k = get(o, "key") as? String, let own, let key = Key(openRSA(k, own)) { shared[id] = key }
        }
        var out: [Entry] = []
        for c in get(sync, "ciphers") as? [Any] ?? [] where get(c, "deletedDate") == nil {
            var key = account
            if let o = get(c, "organizationId") as? String {
                guard let k = shared[o] else { continue }
                key = k
            }
            // Newer entries have a key of their own.
            if let one = get(c, "key") as? String {
                guard let k = Key(open(one, key)) else { continue }
                key = k
            }
            let id = get(c, "id") as? String ?? ""
            if let whole = get(c, "data") as? String, whole.contains("format_version") {
                if let i = Inside(whole, key) { out.append(Entry(id: id, name: i.name, user: i.user, key: key, closed: .whole(whole))) }
                continue
            }
            guard let name = openText(get(c, "name"), key) else { continue }
            let login = get(c, "login")
            let fields = (get(c, "fields") as? [Any] ?? []).filter { get($0, "type") as? Int == 1 }
            out.append(Entry(id: id, name: name, user: openText(get(login, "username"), key) ?? "", key: key,
                             closed: .fields(password: get(login, "password") as? String,
                                             hidden: fields.compactMap { f in (get(f, "value") as? String).map { (openText(get(f, "name"), key) ?? "", $0) } })))
        }
        return out.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// Which entry a host means: the name as it is written, or the entry's id.
    static func find(_ all: [Entry], _ wanted: String) throws -> Entry {
        let w = wanted.trimmingCharacters(in: .whitespaces)
        if let e = all.first(where: { $0.id.lowercased() == w.lowercased() }) { return e }
        let same = all.filter { $0.name.trimmingCharacters(in: .whitespaces).lowercased() == w.lowercased() }
        guard let e = same.first else { throw Trouble(tr("„\(w)“ gibt es in Vaultwarden nicht.", "“\(w)” does not exist in Vaultwarden.")) }
        guard same.count == 1 else { throw Trouble(tr("„\(w)“ gibt es in Vaultwarden mehrmals.", "“\(w)” exists more than once in Vaultwarden.")) }
        return e
    }

    // MARK: The server

    struct Trouble: LocalizedError {
        let text: String
        init(_ t: String) { text = t }
        var errorDescription: String? { text }
    }

    /// The account asks for the code of the authenticator app; `wrong`: the last one was.
    struct CodeWanted: Error { var wrong: Bool }

    struct SignIn: Sendable {
        var server: String
        var email: String
        var device: String
        var password: String
        /// The code of the authenticator app, when the server asked for one.
        var code: String?
        /// What the server gave this device after an earlier code: no new one is needed.
        var trusted: String?
        /// A vault that is only weakly protected is opened as well (Safety.weakVaultOk).
        var weakOk = false
    }

    /// An open vault: the entries and what reads them anew.
    struct Opened: Sendable {
        var entries: [Entry]
        fileprivate var base = ""
        fileprivate var token = ""
        fileprivate var key = Key.pair(enc: Data(), mac: Data())

        init(demo: [Entry]) { entries = demo }

        fileprivate init(base: String, token: String, key: Key) async throws {
            (self.base, self.token, self.key) = (base, token, key)
            entries = []
            entries = try await read()
        }

        func read() async throws -> [Entry] {
            let (status, v) = try await ask(base, "/api/sync?excludeDomains=true", token: token)
            guard status == 200, get(v, "ciphers") is [Any] else { throw Trouble(refusal(status, v)) }
            return Vaultwarden.entries(v, key)
        }
    }

    /// The address without what a browser puts behind it. Only https – the hash of the
    /// master password goes over it; http only on this very device (tests).
    static func baseURL(_ server: String) throws -> String {
        var s = String(server.trimmingCharacters(in: .whitespaces).split(separator: "#", omittingEmptySubsequences: false).first ?? "")
        while s.hasSuffix("/") { s.removeLast() }
        if !s.contains("://") { s = "https://" + s }
        guard let u = URL(string: s), let host = u.host(), !host.isEmpty else { throw Trouble(tr("Die Adresse des Servers ist nicht lesbar.", "The server's address is not readable.")) }
        guard u.scheme?.lowercased() == "https" || (u.scheme?.lowercased() == "http" && ["localhost", "127.0.0.1"].contains(host)) else {
            throw Trouble(tr("Vaultwarden nur über https:// – sonst ginge die Anmeldung offen über das Netz.", "Vaultwarden only via https:// – otherwise the login would cross the network in the open."))
        }
        return s
    }

    /// Follows no redirect: the sign-in goes to the address that was entered or nowhere.
    private final class Straight: NSObject, URLSessionTaskDelegate, Sendable {
        func urlSession(_ s: URLSession, task: URLSessionTask, willPerformHTTPRedirection r: HTTPURLResponse, newRequest: URLRequest) async -> URLRequest? { nil }
    }

    private static let session: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        c.timeoutIntervalForRequest = 20
        c.timeoutIntervalForResource = 60
        c.urlCache = nil
        c.httpCookieStorage = nil
        return URLSession(configuration: c, delegate: Straight(), delegateQueue: nil)
    }()

    private static func ask(_ base: String, _ path: String, token: String? = nil, json: [String: String]? = nil, form: [(String, String)]? = nil) async throws -> (Int, Any?) {
        guard let url = URL(string: base + path) else { throw Trouble(tr("Die Adresse des Servers ist nicht lesbar.", "The server's address is not readable.")) }
        var r = URLRequest(url: url)
        // The server leaves out newer kinds of entries for clients that don't say their
        // version, and lets nobody into an account of the newer form (Cose.swift) below this.
        r.setValue("2026.10.2", forHTTPHeaderField: "Bitwarden-Client-Version")
        if let token { r.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        if let json {
            r.httpMethod = "POST"
            r.setValue("application/json", forHTTPHeaderField: "Content-Type")
            r.httpBody = try JSONSerialization.data(withJSONObject: json)
        }
        if let form {
            r.httpMethod = "POST"
            r.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
            let plain = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")
            func one(_ s: String) -> String { s.addingPercentEncoding(withAllowedCharacters: plain) ?? "" }
            r.httpBody = Data(form.map { "\(one($0.0))=\(one($0.1))" }.joined(separator: "&").utf8)
        }
        do {
            let (data, reply) = try await session.data(for: r)
            return ((reply as? HTTPURLResponse)?.statusCode ?? 0, try? JSONSerialization.jsonObject(with: data))
        } catch let e as URLError {
            let host = url.host() ?? base
            switch e.code {
            case .cancelled: throw CancellationError()
            case .serverCertificateUntrusted, .serverCertificateHasBadDate, .serverCertificateNotYetValid, .serverCertificateHasUnknownRoot, .secureConnectionFailed:
                throw Trouble(tr("Die gesicherte Verbindung zu „\(host)“ kam nicht zustande: Das Zertifikat ist auf diesem Gerät nicht anerkannt, oder der Server spricht dort kein HTTPS. Es wird nichts übertragen.", "The secure connection to “\(host)” could not be established: the certificate is not trusted on this device, or the server does not speak HTTPS there. Nothing is transmitted."))
            default:
                throw Trouble(tr("Server \(host) nicht erreichbar – im Heimnetz oder über Tailscale verbunden?", "Server \(host) not reachable – are you on the home network or connected via Tailscale?"))
            }
        }
    }

    /// What the server said, in its own words where it has some.
    private static func refusal(_ status: Int, _ v: Any?) -> String {
        for m in [get(get(v, "errorModel"), "message"), get(v, "message"), get(v, "error_description")] {
            if let m = m as? String, !m.isEmpty { return tr("Vaultwarden lehnt ab: \(m)", "Vaultwarden refuses: \(m)") }
        }
        switch status {
        case 404: return tr("Unter dieser Adresse antwortet kein Vaultwarden.", "No Vaultwarden answers at this address.")
        case 429: return tr("Zu viele Versuche – Vaultwarden nimmt gerade keine Anmeldung an.", "Too many attempts – Vaultwarden is not accepting logins right now.")
        default: return tr("Vaultwarden antwortet mit \(status).", "Vaultwarden responds with \(status).")
        }
    }

    /// Signs in and opens the entries; also what makes further codes unnecessary here.
    /// Runs off the main thread: the key is slow to make on purpose.
    @concurrent static func signIn(_ s: SignIn) async throws -> (Opened, trusted: String?) {
        let base = try baseURL(s.server)
        let email = s.email.trimmingCharacters(in: .whitespaces).lowercased()
        var (status, v) = try await ask(base, "/identity/accounts/prelogin", json: ["email": email])
        if status == 404 { (status, v) = try await ask(base, "/api/accounts/prelogin", json: ["email": email]) }
        guard status == 200, v is [String: Any] else { throw Trouble(refusal(status, v)) }
        let master = try Kdf(v, weakOk: s.weakOk).masterKey(s.password, email: email)
        try Task.checkCancellation()
        var form = [("grant_type", "password"), ("username", email), ("password", passwordHash(master, s.password)), ("scope", "api offline_access"),
                    ("client_id", "mobile"), ("deviceType", "1"), ("deviceIdentifier", s.device), ("deviceName", "Remotes! Commander")]
        // 0: the authenticator app; 5: this device was trusted after an earlier code.
        if let c = s.code {
            form += [("twoFactorProvider", "0"), ("twoFactorToken", c.filter { !$0.isWhitespace }), ("twoFactorRemember", "1")]
        } else if let t = s.trusted {
            form += [("twoFactorProvider", "5"), ("twoFactorToken", t), ("twoFactorRemember", "1")]
        }
        (status, v) = try await ask(base, "/identity/connect/token", form: form)
        guard status == 200, let token = get(v, "access_token") as? String else {
            guard let ways = get(v, "twoFactorProviders") as? [Any] else {
                // A wrong code is refused in words only, with the server's time and our address in them.
                let why = refusal(status, v)
                if s.code != nil, ["totp code", "two-step token"].contains(where: why.lowercased().contains) { throw CodeWanted(wrong: true) }
                throw Trouble(why)
            }
            if ways.contains(where: { "\($0)" == "0" }) { throw CodeWanted(wrong: s.code != nil) }
            throw Trouble(tr("Das Konto verlangt eine zweite Anmeldestufe, die hier nicht geht (nur Codes einer Authenticator-App).", "The account requires a second login step that is not possible here (only codes from an authenticator app)."))
        }
        guard let key = Key(open(get(v, "key") as? String, stretch(master))) else {
            throw Trouble(tr("Der Schlüssel des Kontos lässt sich nicht öffnen.", "The account's key cannot be opened."))
        }
        return (try await Opened(base: base, token: token, key: key), get(v, "twoFactorToken") as? String)
    }
}

#if targetEnvironment(simulator)
extension Vaultwarden {
    /// Tries the whole way against a test server (the one of src/vaultwarden.rs, `serve`).
    static func probe(_ a: [String]) async {
        var s = SignIn(server: a[0], email: a[1], device: "probe", password: a[2], code: nil, trusted: nil)
        func step(_ name: String) async -> (Opened, trusted: String?)? {
            do {
                let r = try await signIn(s)
                print("TRESOR-PROBE \(name): offen, \(r.0.entries.count) Einträge")
                return r
            } catch let c as CodeWanted { print("TRESOR-PROBE \(name): Code verlangt, falsch=\(c.wrong)") } catch { print("TRESOR-PROBE \(name): \(error.localizedDescription)") }
            return nil
        }
        _ = await step("ohne Code")
        s.code = "000000"
        _ = await step("falscher Code")
        s.code = a[3]
        s.trusted = await step("mit Code")?.trusted
        s.code = nil
        let o = await step("vertrautes Gerät")?.0
        for e in a[4...] {
            // Test entries only: their passwords are made up.
            do { print("TRESOR-PROBE \(e) → \(try find(o?.entries ?? [], e).password ?? "kein Kennwort")") } catch { print("TRESOR-PROBE \(e): \(error.localizedDescription)") }
        }
        s.password = "falsch"
        _ = await step("falsches Kennwort")
        print("TRESOR-PROBE Ende")
    }
}
#endif
