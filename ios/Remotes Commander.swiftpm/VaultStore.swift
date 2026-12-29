import CryptoKit
import Foundation
import Security

// Where the hosts (with their passwords) and the state last shared by the sync are kept on
// this device: encrypted with a key of its own from the keychain. Earlier builds kept them
// as plain files, protected by the device's encryption alone.
//
// Which of the two is in force is told by the files themselves: is there a "vault.sealed",
// it counts; otherwise "vault.json" does. The encrypted file gets that name only after it
// was read back and compared. The plain files stay until the person says that all hosts are
// there (`forgetPlain`), and `goBack` returns to them. Free of screens, so that a check on
// the Mac can run it with a folder and a key of its own.

/// Why the stored data can't be used. Nothing is saved over it then.
enum VaultTrouble: Error, Equatable {
    /// The device is locked: the file or the keychain can't be read right now.
    case locked
    /// The file is there, its key is not (a device backup brought to another device).
    case noKey
    /// The file is there and the key too, but they don't fit, or the content makes no sense.
    case damaged
    /// The keychain or the storage refuses; the system's words.
    case refused(String)

    var text: String {
        switch self {
        case .locked: return tr("Das Gerät gibt die gespeicherten Daten gerade nicht frei. Einmal sperren und entsperren, dann erneut versuchen.", "The device is not releasing the stored data right now. Lock and unlock it once, then try again.")
        case .noKey: return tr("Die Hosts sind verschlüsselt gespeichert, aber der Schlüssel dazu fehlt auf diesem Gerät. Das kommt vor, wenn die App aus einem Backup auf ein anderes Gerät kam.", "The hosts are stored encrypted, but the key for them is missing on this device. This happens when the app came to another device from a device backup.")
        case .damaged: return tr("Die Datei mit den Hosts lässt sich nicht lesen.", "The file with the hosts cannot be read.")
        case .refused(let why): return why
        }
    }
}

/// Where the key is kept (the check on the Mac brings its own).
protocol VaultKeyPlace {
    /// nil: there is none.
    func read() throws -> Data?
    func add(_ key: Data) throws
}

/// In the keychain, readable while the device is unlocked. Not in the iCloud keychain. It
/// goes along in an encrypted device backup, so that a restored device can read its hosts.
struct KeychainVaultKey: VaultKeyPlace {
    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "RemotesCommander.vault", kSecAttrAccount as String: "vault-key",
         kSecAttrSynchronizable as String: false]
    }

    func read() throws -> Data? {
        var q = query
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &out)
        switch status {
        case errSecSuccess: return out as? Data
        case errSecItemNotFound: return nil
        case errSecInteractionNotAllowed: throw VaultTrouble.locked
        default: throw Self.refusal(status)
        }
    }

    func add(_ key: Data) throws {
        var item = query
        item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlocked
        item[kSecValueData as String] = key
        let status = SecItemAdd(item as CFDictionary, nil)
        if status == errSecInteractionNotAllowed { throw VaultTrouble.locked }
        guard status == errSecSuccess else { throw Self.refusal(status) }
    }

    private static func refusal(_ status: OSStatus) -> VaultTrouble {
        let words = (SecCopyErrorMessageString(status, nil) as String?) ?? ""
        return .refused(tr("Der Schlüsselbund lehnt ab (\(status)). \(words)", "The keychain refuses (\(status)). \(words)"))
    }
}

final class VaultStore {
    enum File: String, CaseIterable {
        /// Hosts, snippets, settings.
        case vault = "vault"
        /// The state last shared by the sync: the hosts once more.
        case syncBase = "sync_base"
    }

    let folder: URL
    private let place: VaultKeyPlace
    /// Kept once it was read: saving then needs no keychain.
    private var key: SymmetricKey?

    init(folder: URL, place: VaultKeyPlace = KeychainVaultKey()) {
        self.folder = folder
        self.place = place
    }

    private var files: FileManager { .default }
    func plain(_ f: File) -> URL { folder.appendingPathComponent(f.rawValue + ".json") }
    func sealed(_ f: File) -> URL { folder.appendingPathComponent(f.rawValue + ".sealed") }
    /// Written by `goBack`: the encrypted file of before, out of force. As long as it is
    /// there, the person wants the old way.
    private var retired: URL { folder.appendingPathComponent("vault.sealed-alt") }

    private func there(_ u: URL) -> Bool { files.fileExists(atPath: u.path) }

    /// The encrypted files are in force.
    var isSealed: Bool { there(sealed(.vault)) }
    /// The person went back to the old way and stays there until asking for the new one.
    var staysPlain: Bool { !isSealed && there(retired) }
    /// Encrypted, and the plain file of before is still there.
    var plainLeft: Bool { isSealed && there(plain(.vault)) }

    // MARK: Reading and writing

    /// nil: nothing is stored yet.
    func read(_ f: File) throws -> Data? {
        let u = isSealed ? sealed(f) : plain(f)
        guard there(u) else { return nil }
        // Only the device's own lock keeps an existing file from being read.
        guard let d = try? Data(contentsOf: u) else { throw VaultTrouble.locked }
        return isSealed ? try open(d, f) : d
    }

    func write(_ f: File, _ data: Data) throws {
        // Nothing stored at all: encrypted from the start. If the keychain refuses, the plain
        // file is better than losing what was entered; `seal` tries again at the next start.
        if f == .vault, !isSealed, !staysPlain, !there(plain(.vault)), (try? put(data, as: .vault)) != nil { return }
        if isSealed {
            try save(try close(data, f), to: sealed(f))
        } else {
            try save(data, to: plain(f))
        }
    }

    /// Only for the sync's state (the sync was switched off).
    func drop(_ f: File) {
        guard f != .vault else { return }
        for u in [sealed(f), plain(f)] where there(u) { try? files.removeItem(at: u) }
    }

    private func save(_ data: Data, to u: URL) throws {
        #if os(iOS)
        try data.write(to: u, options: [.atomic, .completeFileProtection])
        #else
        try data.write(to: u, options: .atomic)
        #endif
    }

    // MARK: From one way to the other

    /// Puts what is stored in plain files into encrypted ones. Those count only once they were
    /// read back and are the same; the plain files stay where they are, but no longer go into
    /// device backups. Does nothing if that has happened already or nothing is stored.
    func seal() throws {
        guard !isSealed, there(plain(.vault)) else { return }
        guard let data = try read(.vault) else { return }
        if let base = try read(.syncBase) { try put(base, as: .syncBase) } else if there(sealed(.syncBase)) { try files.removeItem(at: sealed(.syncBase)) }
        try put(data, as: .vault)
        if there(retired) { try? files.removeItem(at: retired) }
        for f in File.allCases { backedUp(plain(f), false) }
    }

    /// The way back: `vault` and `base`, as they are now, go into the plain files, and those count.
    func goBack(vault: Data, base: Data?) throws {
        guard isSealed else { return }
        for (f, d) in [(File.syncBase, base), (.vault, vault)] {
            guard let d else {
                if there(plain(f)) { try files.removeItem(at: plain(f)) }
                continue
            }
            try save(d, to: plain(f))
            guard try Data(contentsOf: plain(f)) == d else { throw VaultTrouble.damaged }
            backedUp(plain(f), true)
        }
        if there(retired) { try files.removeItem(at: retired) }
        try files.moveItem(at: sealed(.vault), to: retired)
        if there(sealed(.syncBase)) { try? files.removeItem(at: sealed(.syncBase)) }
    }

    /// The person has said that all hosts are there: the plain files of before go.
    func forgetPlain() throws {
        // Never without the encrypted one being readable right now.
        guard isSealed, try read(.vault) != nil else { throw VaultTrouble.damaged }
        for f in File.allCases where there(plain(f)) { try files.removeItem(at: plain(f)) }
    }

    /// Data that can't be read makes room for a new start, or for the plain file of before if
    /// it is still there. It is kept under another name.
    func setAside() throws {
        let stamp = Int(Date().timeIntervalSince1970)
        let was = isSealed
        for f in File.allCases {
            let u = was ? sealed(f) : plain(f)
            if there(u) { try files.moveItem(at: u, to: folder.appendingPathComponent("\(u.lastPathComponent)-unlesbar-\(stamp)")) }
        }
        key = nil
    }

    private func backedUp(_ u: URL, _ on: Bool) {
        guard there(u) else { return }
        var u = u
        var v = URLResourceValues()
        v.isExcludedFromBackup = !on
        try? u.setResourceValues(v)
    }

    // MARK: Encrypting

    /// "RC2V", then the version of the form; what follows is AES-256-GCM (nonce, text, tag).
    private static let head = Data("RC2V".utf8) + [1]

    private func wanted(create: Bool) throws -> SymmetricKey {
        if let key { return key }
        if let d = try place.read() {
            guard d.count == 32 else { throw VaultTrouble.damaged }
            let k = SymmetricKey(data: d)
            key = k
            return k
        }
        guard create else { throw VaultTrouble.noKey }
        let new = SymmetricKey(size: .bits256)
        let bytes = new.withUnsafeBytes { Data($0) }
        try place.add(bytes)
        // Only what the keychain gives back is used for anything.
        guard try place.read() == bytes else { throw VaultTrouble.noKey }
        key = new
        return new
    }

    private func close(_ d: Data, _ f: File, create: Bool = false) throws -> Data {
        let k = try wanted(create: create)
        guard let box = try? AES.GCM.seal(d, using: k, authenticating: Self.head + Data(f.rawValue.utf8)).combined else { throw VaultTrouble.damaged }
        return Self.head + box
    }

    private func open(_ d: Data, _ f: File) throws -> Data {
        let k = try wanted(create: false)
        guard d.starts(with: Self.head), let box = try? AES.GCM.SealedBox(combined: d.dropFirst(Self.head.count)),
              let plain = try? AES.GCM.open(box, using: k, authenticating: Self.head + Data(f.rawValue.utf8)) else { throw VaultTrouble.damaged }
        return plain
    }

    /// Writes an encrypted file under a name of its own, reads it back, compares, and only
    /// then gives it the name under which it counts.
    private func put(_ data: Data, as f: File) throws {
        let new = folder.appendingPathComponent(f.rawValue + ".sealed-neu")
        try save(try close(data, f, create: true), to: new)
        guard let back = try? Data(contentsOf: new), try open(back, f) == data else {
            try? files.removeItem(at: new)
            throw VaultTrouble.damaged
        }
        if there(sealed(f)) { try files.removeItem(at: sealed(f)) }
        try files.moveItem(at: new, to: sealed(f))
    }
}
