import Foundation
import CryptoKit
import CommonCrypto

// The encrypted backup file (".sshc"), the same format as the Windows app:
// PBKDF2-HMAC-SHA256 (600 000 rounds) → 256-bit key → AES-256-GCM.
// See EXPORT-FORMAT.md next to the Windows app.

struct KeyFile: Codable, Hashable {
    var name: String
    var privateKey: String
    var publicKey: String

    enum CodingKeys: String, CodingKey {
        case name
        case privateKey = "private"
        case publicKey = "public"
    }
}

struct BackupContents: Codable {
    var app = "SSH Commander"
    var version = 1
    var created: UInt64 = now()
    var vault = Vault()
    var keys: [KeyFile]? = nil
    var sshConfig: String? = nil
    var knownHosts: String? = nil
    /// Present in the shared sync file: revision and registered devices.
    var sync: SyncInfo? = nil
}

struct SyncDevice: Codable, Hashable, Identifiable {
    var id = ""
    var name = ""
    var platform = ""
    var lastSeen: UInt64 = 0

    init(id: String = "", name: String = "", platform: String = "", lastSeen: UInt64 = 0) {
        self.id = id
        self.name = name
        self.platform = platform
        self.lastSeen = lastSeen
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? ""
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        platform = try c.decodeIfPresent(String.self, forKey: .platform) ?? ""
        lastSeen = try c.decodeIfPresent(UInt64.self, forKey: .lastSeen) ?? 0
    }
}

struct SyncInfo: Codable, Hashable {
    var revision: UInt64 = 0
    var writer = ""
    var devices: [SyncDevice] = []

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        revision = try c.decodeIfPresent(UInt64.self, forKey: .revision) ?? 0
        writer = try c.decodeIfPresent(String.self, forKey: .writer) ?? ""
        devices = try c.decodeIfPresent([SyncDevice].self, forKey: .devices) ?? []
    }
}

/// The outer layer of a backup file, unpacked but not yet decrypted.
struct SealedFile {
    let salt: Data
    let rounds: Int
    let nonce: Data
    let data: Data
}

private struct Envelope: Codable {
    var format: String
    var version: Int
    var kdf: String
    var rounds: Int?
    var mCost: Int?
    var tCost: Int?
    var pCost: Int?
    var salt: String
    var cipher: String
    var nonce: String
    var data: String
}

enum BackupError: LocalizedError {
    case notABackup, newerVersion, damaged, wrongPassword, unreadable, argon2, failed

    var errorDescription: String? {
        switch self {
        case .notABackup: return tr("Das ist keine Backup-Datei von Remotes! Commander.", "This is not a Remotes! Commander backup file.")
        case .newerVersion: return tr("Diese Datei stammt aus einer neueren Version. Bitte Remotes! Commander aktualisieren.", "This file comes from a newer version. Please update Remotes! Commander.")
        case .damaged: return tr("Die Datei ist beschädigt.", "The file is damaged.")
        case .wrongPassword: return tr("Falsches Passwort – oder die Datei wurde verändert.", "Wrong password – or the file was modified.")
        case .unreadable: return tr("Der Inhalt der Datei ist unlesbar.", "The file's content is unreadable.")
        case .argon2: return tr("Dieses Backup wurde mit einer frühen Testversion erstellt. Bitte am PC ein neues Backup erstellen.", "This backup was made with an early test version. Please create a new backup on the PC.")
        case .failed: return tr("Verschlüsselung fehlgeschlagen.", "Encryption failed.")
        }
    }
}

enum Backup {
    static let format = "ssh-commander-export"
    static let rounds = 600_000
    static let fileExtension = "sshc"

    static func pbkdf2(_ password: String, salt: Data, rounds: Int) -> Data? {
        let pwLength = password.utf8.count
        let saltBytes = [UInt8](salt)
        var key = [UInt8](repeating: 0, count: 32)
        // The String is passed as a C string; its UTF-8 length is given separately.
        let status = CCKeyDerivationPBKDF(
            CCPBKDFAlgorithm(kCCPBKDF2),
            password, pwLength,
            saltBytes, saltBytes.count,
            CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), UInt32(rounds),
            &key, key.count
        )
        return Int(status) == kCCSuccess ? Data(key) : nil
    }

    static func randomBytes(_ n: Int) -> Data {
        var bytes = [UInt8](repeating: 0, count: n)
        _ = SecRandomCopyBytes(kSecRandomDefault, n, &bytes)
        return Data(bytes)
    }

    static func encrypt(_ contents: BackupContents, password: String) throws -> Data {
        let salt = randomBytes(16)
        guard let key = pbkdf2(password, salt: salt, rounds: rounds) else { throw BackupError.failed }
        return try seal(contents, key: key, salt: salt, rounds: rounds)
    }

    /// Encrypts with a key that was derived before (the sync reuses it); fresh nonce every time.
    static func seal(_ contents: BackupContents, key: Data, salt: Data, rounds: Int) throws -> Data {
        let nonceBytes = randomBytes(12)
        let plain = try JSONEncoder.snake.encode(contents)
        let sealed = try AES.GCM.seal(plain, using: SymmetricKey(data: key), nonce: AES.GCM.Nonce(data: nonceBytes))
        let env = Envelope(
            format: format, version: 1, kdf: "pbkdf2-sha256", rounds: rounds,
            mCost: nil, tCost: nil, pCost: nil,
            salt: salt.base64EncodedString(), cipher: "aes-256-gcm",
            nonce: nonceBytes.base64EncodedString(),
            data: (sealed.ciphertext + sealed.tag).base64EncodedString()
        )
        return try JSONEncoder.snake.encode(env)
    }

    static func decrypt(_ file: Data, password: String) throws -> BackupContents {
        let sealed = try unpack(file)
        guard let key = pbkdf2(password, salt: sealed.salt, rounds: sealed.rounds) else { throw BackupError.damaged }
        return try open(sealed, key: key)
    }

    static func unpack(_ file: Data) throws -> SealedFile {
        guard let env = try? JSONDecoder.snake.decode(Envelope.self, from: file),
              env.format == format, env.cipher == "aes-256-gcm" else { throw BackupError.notABackup }
        if env.version > 1 { throw BackupError.newerVersion }
        if env.kdf == "argon2id" { throw BackupError.argon2 }
        guard env.kdf == "pbkdf2-sha256", let r = env.rounds, (1_000...10_000_000).contains(r),
              let salt = Data(base64Encoded: env.salt),
              let nonce = Data(base64Encoded: env.nonce),
              let data = Data(base64Encoded: env.data), data.count > 16 else { throw BackupError.damaged }
        return SealedFile(salt: salt, rounds: r, nonce: nonce, data: data)
    }

    static func open(_ f: SealedFile, key: Data) throws -> BackupContents {
        let (nonce, data) = (f.nonce, f.data)
        let plain: Data
        do {
            let box = try AES.GCM.SealedBox(
                nonce: AES.GCM.Nonce(data: nonce),
                ciphertext: data.prefix(data.count - 16),
                tag: data.suffix(16)
            )
            plain = try AES.GCM.open(box, using: SymmetricKey(data: key))
        } catch {
            throw BackupError.wrongPassword
        }
        guard let contents = try? JSONDecoder.snake.decode(BackupContents.self, from: plain) else {
            throw BackupError.unreadable
        }
        return contents
    }

    /// Self-check against the Windows app: PBKDF2("passwd", "salt", 1) starts with 55 ac 04 6e.
    static func selfTest() -> Bool {
        guard let k = pbkdf2("passwd", salt: Data("salt".utf8), rounds: 1) else { return false }
        return Array(k.prefix(4)) == [0x55, 0xac, 0x04, 0x6e]
    }
}

// MARK: - ssh_config

/// A Host block of an ssh config: names (lower-case) and the raw text.
struct ConfigBlock {
    var names: [String]
    var text: String
}

enum SSHConfig {
    static func blocks(_ text: String) -> [ConfigBlock] {
        var out = [ConfigBlock(names: [], text: "")]
        for line in text.components(separatedBy: "\n") {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            let lower = trimmed.lowercased()
            let keyword = lower.split(whereSeparator: { $0 == " " || $0 == "\t" || $0 == "=" }).first.map(String.init) ?? ""
            if keyword == "host" || keyword == "match" {
                let rest = String(trimmed.dropFirst(keyword.count))
                    .trimmingCharacters(in: CharacterSet(charactersIn: " \t="))
                let names = keyword == "host"
                    ? rest.split(whereSeparator: { $0 == " " || $0 == "\t" }).map { $0.lowercased() }
                    : ["match " + rest.lowercased()]
                out.append(ConfigBlock(names: names, text: ""))
            }
            out[out.count - 1].text += line + "\n"
        }
        return out
    }

    /// Existing config plus incoming blocks whose names it doesn't have yet.
    static func merge(existing: String, incoming: String) -> (String, Int) {
        let have = Set(blocks(existing).flatMap { $0.names })
        var extra = ""
        var added = 0
        for b in blocks(incoming) where !b.names.isEmpty && !b.names.contains(where: have.contains) {
            if !extra.isEmpty { extra += "\n" }
            extra += b.text.trimmingCharacters(in: .whitespacesAndNewlines) + "\n"
            added += 1
        }
        if added == 0 { return (existing, 0) }
        var out = existing
        if !out.isEmpty && !out.hasSuffix("\n") { out += "\n" }
        out += tr("\n# Aus SSH-Commander-Backup übernommen\n", "\n# Imported from SSH Commander backup\n") + extra
        return (out, added)
    }

    struct Resolved {
        var hostName: String?
        var user: String?
        var port: Int?
        var identityFile: String?
    }

    /// What the config says for an alias (first value wins, like ssh).
    static func resolve(_ alias: String, in text: String) -> Resolved {
        var r = Resolved()
        let a = alias.lowercased()
        for b in blocks(text) where b.names.contains(a) || b.names.contains("*") {
            for line in b.text.components(separatedBy: "\n").dropFirst() {
                let parts = line.trimmingCharacters(in: .whitespaces)
                    .split(maxSplits: 1, whereSeparator: { $0 == " " || $0 == "\t" || $0 == "=" })
                guard parts.count == 2 else { continue }
                let key = parts[0].lowercased()
                let value = parts[1].trimmingCharacters(in: CharacterSet(charactersIn: " \t=\""))
                switch key {
                case "hostname" where r.hostName == nil: r.hostName = value
                case "user" where r.user == nil: r.user = value
                case "port" where r.port == nil: r.port = Int(value)
                case "identityfile" where r.identityFile == nil: r.identityFile = value
                default: break
                }
            }
        }
        return r
    }
}

// MARK: - known_hosts

enum KnownHosts {
    enum Result { case match, unknown, mismatch }

    /// The name known_hosts uses for a host and port.
    static func pattern(host: String, port: Int) -> String {
        port == 22 ? host.lowercased() : "[\(host.lowercased())]:\(port)"
    }

    /// `key` is "type base64", as in a known_hosts line.
    static func check(_ text: String, host: String, key: String) -> Result {
        let keyParts = key.split(separator: " ")
        guard keyParts.count >= 2 else { return .unknown }
        var sawSameType = false
        for raw in text.components(separatedBy: "\n") {
            var fields = raw.split(whereSeparator: { $0 == " " || $0 == "\t" }).map(String.init)
            if fields.first?.hasPrefix("@") == true { continue }
            guard fields.count >= 3, !fields[0].hasPrefix("#") else { continue }
            let names = fields.removeFirst()
            guard names.split(separator: ",").contains(where: { matches(String($0), host) }) else { continue }
            if fields[0] == keyParts[0] {
                if fields[1] == keyParts[1] { return .match }
                sawSameType = true
            }
        }
        return sawSameType ? .mismatch : .unknown
    }

    /// Whether any key is remembered for the host, of whatever kind.
    static func knows(_ text: String, host: String) -> Bool {
        text.components(separatedBy: "\n").contains { raw in
            let fields = raw.split(whereSeparator: { $0 == " " || $0 == "\t" })
            guard fields.count >= 3, !fields[0].hasPrefix("#"), !fields[0].hasPrefix("@") else { return false }
            return fields[0].split(separator: ",").contains { matches(String($0), host) }
        }
    }

    private static func matches(_ entry: String, _ host: String) -> Bool {
        if entry.hasPrefix("|1|") {
            let parts = entry.dropFirst(3).split(separator: "|")
            guard parts.count == 2, let salt = Data(base64Encoded: String(parts[0])),
                  let hash = Data(base64Encoded: String(parts[1])) else { return false }
            let mac = HMAC<Insecure.SHA1>.authenticationCode(for: Data(host.utf8), using: SymmetricKey(data: salt))
            return Data(mac) == hash
        }
        return entry.lowercased() == host
    }

    static func mergeLines(existing: String, incoming: String) -> (String, Int) {
        let have = Set(existing.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespaces) })
        var out = existing
        var added = 0
        for line in incoming.components(separatedBy: "\n").map({ $0.trimmingCharacters(in: .whitespaces) })
        where !line.isEmpty && !line.hasPrefix("#") && !have.contains(line) {
            if !out.isEmpty && !out.hasSuffix("\n") { out += "\n" }
            out += line + "\n"
            added += 1
        }
        return (out, added)
    }
}
