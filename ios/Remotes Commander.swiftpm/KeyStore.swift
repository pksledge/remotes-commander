import Foundation
import Security
import CryptoKit

/// An SSH key pair, kept in the iOS keychain (only on this device, only while unlocked).
struct StoredKey: Codable, Identifiable, Hashable {
    var name: String
    var privateKey: String
    var publicKey: String

    var id: String { name }

    var kind: String {
        publicKey.split(separator: " ").first.map(String.init) ?? "unbekannt"
    }

    var comment: String {
        let parts = publicKey.split(separator: " ")
        return parts.count > 2 ? parts[2...].joined(separator: " ") : ""
    }

    /// SHA256 fingerprint as shown by ssh-keygen -l.
    var fingerprint: String {
        let parts = publicKey.split(separator: " ")
        guard parts.count >= 2, let blob = Data(base64Encoded: String(parts[1])) else { return "" }
        let digest = SHA256.hash(data: blob)
        return "SHA256:" + Data(digest).base64EncodedString().replacingOccurrences(of: "=", with: "")
    }
}

enum Keychain {
    private static let service = "SSHCommander.keys"

    static func loadAll() -> [StoredKey] {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecReturnData as String: true,
            kSecReturnAttributes as String: true,
            kSecMatchLimit as String: kSecMatchLimitAll,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess,
              let items = out as? [[String: Any]] else { return [] }
        return items.compactMap { item in
            guard let data = item[kSecValueData as String] as? Data else { return nil }
            return try? JSONDecoder().decode(StoredKey.self, from: data)
        }
        .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    @discardableResult
    static func save(_ key: StoredKey) -> Bool {
        delete(key.name)
        guard let data = try? JSONEncoder().encode(key) else { return false }
        let item: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.name,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecValueData as String: data,
        ]
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    static func delete(_ name: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: name,
        ]
        SecItemDelete(query as CFDictionary)
    }
}

enum KeyGen {
    /// A new Ed25519 key in OpenSSH format, usable on the PC as well.
    static func ed25519(name: String, comment: String) -> StoredKey {
        let priv = Curve25519.Signing.PrivateKey()
        let pub = priv.publicKey.rawRepresentation

        var pubBlob = Data()
        pubBlob.sshString("ssh-ed25519")
        pubBlob.sshString(pub)
        let publicLine = "ssh-ed25519 " + pubBlob.base64EncodedString() + (comment.isEmpty ? "" : " " + comment)

        var section = Data()
        let check = UInt32.random(in: 0...UInt32.max)
        section.sshUInt32(check)
        section.sshUInt32(check)
        section.sshString("ssh-ed25519")
        section.sshString(pub)
        section.sshString(priv.rawRepresentation + pub)
        section.sshString(comment)
        var pad: UInt8 = 1
        while section.count % 8 != 0 {
            section.append(pad)
            pad += 1
        }

        var blob = Data("openssh-key-v1".utf8)
        blob.append(0)
        blob.sshString("none")
        blob.sshString("none")
        blob.sshString(Data())
        blob.sshUInt32(1)
        blob.sshString(pubBlob)
        blob.sshString(section)

        let b64 = blob.base64EncodedString(options: [.lineLength64Characters, .endLineWithLineFeed])
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\n\(b64)\n-----END OPENSSH PRIVATE KEY-----\n"
        return StoredKey(name: name, privateKey: pem, publicKey: publicLine)
    }
}

extension Data {
    mutating func sshUInt32(_ v: UInt32) {
        append(contentsOf: [UInt8(v >> 24 & 0xff), UInt8(v >> 16 & 0xff), UInt8(v >> 8 & 0xff), UInt8(v & 0xff)])
    }

    mutating func sshString(_ s: String) {
        sshString(Data(s.utf8))
    }

    mutating func sshString(_ d: Data) {
        sshUInt32(UInt32(d.count))
        append(d)
    }
}
