import CommonCrypto
import CryptoKit
import Foundation

// The newer closed form of Bitwarden accounts (since autumn 2026, "version 2"): the
// account's key is a COSE key, and what it closes is a COSE_Encrypt0 message (RFC 9052)
// with XAES-256-GCM or AES-256-GCM. An entry then is one closed piece with everything in
// it. Only opening: the app never writes into the vault. The same as src/cose.rs in the
// Windows/Mac app, which has the tests.

/// As much of CBOR (RFC 8949) as occurs here.
indirect enum Cbor: Equatable, Sendable {
    case int(Int), bytes(Data), text(String), array([Cbor]), map([(Cbor, Cbor)])
    /// Nothing, true or false, a broken number: not needed.
    case other

    static func == (a: Cbor, b: Cbor) -> Bool {
        switch (a, b) {
        case (.int(let x), .int(let y)): x == y
        case (.bytes(let x), .bytes(let y)): x == y
        case (.text(let x), .text(let y)): x == y
        case (.array(let x), .array(let y)): x == y
        case (.map(let x), .map(let y)): x.count == y.count && zip(x, y).allSatisfy { $0.0 == $1.0 && $0.1 == $1.1 }
        case (.other, .other): true
        default: false
        }
    }

    /// Exactly one item, nothing behind it.
    init?(_ d: Data) {
        var rest = [UInt8](d)[...]
        guard let v = Cbor.item(&rest, 0), rest.isEmpty else { return nil }
        self = v
    }

    subscript(_ label: Int) -> Cbor { find(.int(label)) }
    subscript(_ name: String) -> Cbor { find(.text(name)) }

    private func find(_ key: Cbor) -> Cbor {
        guard case .map(let m) = self else { return .other }
        return m.first { $0.0 == key }?.1 ?? .other
    }

    var int: Int? { if case .int(let n) = self { n } else { nil } }
    var text: String? { if case .text(let t) = self { t } else { nil } }
    var bytes: Data? { if case .bytes(let b) = self { b } else { nil } }
    var list: [Cbor] { if case .array(let l) = self { l } else { [] } }

    private static func take(_ b: inout ArraySlice<UInt8>, _ n: Int) -> ArraySlice<UInt8>? {
        guard n >= 0, b.count >= n else { return nil }
        defer { b = b.dropFirst(n) }
        return b.prefix(n)
    }

    private static func item(_ b: inout ArraySlice<UInt8>, _ depth: Int) -> Cbor? {
        guard depth <= 16, let first = take(&b, 1)?.first else { return nil }
        let (major, low) = (first >> 5, first & 31)
        // "Until the end mark" instead of a length.
        let open = low == 31 && (2...5).contains(major)
        var n = Int.max
        switch low {
        case 0...23: n = Int(low)
        case 24...27:
            guard let raw = take(&b, 1 << Int(low - 24)) else { return nil }
            let wide = raw.reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
            // A broken number may have any bits; everything else must fit.
            guard major == 7 || wide <= UInt64(Int.max) else { return nil }
            n = major == 7 ? 0 : Int(wide)
        default: guard open else { return nil }
        }
        func more(_ b: inout ArraySlice<UInt8>, _ done: Int) -> Bool {
            if open, b.first == 0xff {
                b = b.dropFirst()
                return false
            }
            return done < n
        }
        switch major {
        case 0: return .int(n)
        case 1: return .int(-1 - n)
        case 2, 3:
            var all = Data()
            if open {
                while more(&b, 0) {
                    switch item(&b, depth + 1) {
                    case .bytes(let p)? where major == 2: all += p
                    case .text(let p)? where major == 3: all += Data(p.utf8)
                    default: return nil
                    }
                }
            } else {
                guard let p = take(&b, n) else { return nil }
                all = Data(p)
            }
            return major == 2 ? .bytes(all) : String(data: all, encoding: .utf8).map { .text($0) }
        case 4:
            var l: [Cbor] = []
            while more(&b, l.count) {
                guard let v = item(&b, depth + 1) else { return nil }
                l.append(v)
            }
            return .array(l)
        case 5:
            var m: [(Cbor, Cbor)] = []
            while more(&b, m.count) {
                guard let k = item(&b, depth + 1), let v = item(&b, depth + 1) else { return nil }
                m.append((k, v))
            }
            return .map(m)
        case 6: return item(&b, depth + 1)
        default: return .other
        }
    }
}

enum Cose {
    private static let aesGCM = 3
    private static let xaesGCM = -70010

    /// A COSE key: which way it closes, its name, the key itself.
    struct Key: Sendable, Equatable {
        fileprivate var way: Int
        fileprivate var id: Data
        fileprivate var key: Data

        /// From the bytes of a COSE key, also with the filling that makes it longer than an
        /// older key of 64 bytes.
        init?(_ d: Data) {
            // 4: a symmetric key.
            guard let v = Cbor(d) ?? Cose.unpad(d).flatMap({ Cbor($0) }), v[1].int == 4,
                  let w = v[3].int, [Cose.aesGCM, Cose.xaesGCM].contains(w), let k = v[-1].bytes, k.count == 32 else { return nil }
            (way, id, key) = (w, v[2].bytes ?? Data(), k)
        }
    }

    /// The last byte says how many were added.
    private static func unpad(_ d: Data) -> Data? {
        guard let n = d.last.map(Int.init), n > 0, n <= d.count else { return nil }
        return Data(d.dropLast(n))
    }

    /// Opens a COSE_Encrypt0 message; also what its protected head says.
    private static func openWithHead(_ message: Data, _ key: Key) -> (head: Cbor, plain: Data)? {
        guard let m = Cbor(message)?.list, m.count == 3, let head = m[0].bytes, let data = m[2].bytes, let h = Cbor(head), let iv = m[1][5].bytes,
              // The message says which way and which key; both must be the ones of our key.
              h[1].int == key.way, h[4].bytes.map({ $0 == key.id }) ?? true, head.count <= 0xffff else { return nil }
        // Enc_structure: ["Encrypt0", head, nothing of our own].
        var aad = Data([0x83, 0x68]) + Data("Encrypt0".utf8)
        switch head.count {
        case 0...23: aad.append(0x40 | UInt8(head.count))
        case 24...255: aad += [0x58, UInt8(head.count)]
        default: aad += [0x59, UInt8(head.count >> 8), UInt8(head.count & 0xff)]
        }
        aad += head
        aad.append(0x40)
        guard let plain = key.way == aesGCM ? gcm(key.key, iv, data, aad) : xaes(key.key, iv, data, aad) else { return nil }
        if h[3].text == "application/x.bitwarden.utf8-padded" { return unpad(plain).map { (h, $0) } }
        return (h, plain)
    }

    static func open(_ message: Data, _ key: Key) -> Data? { openWithHead(message, key)?.plain }

    /// Opens the closed piece of a whole entry. The head says what kind of piece it is
    /// (2: such a piece, 1: an entry) – nothing else is taken for one.
    static func openEntry(_ message: Data, _ key: Key) -> Cbor? {
        guard let (h, plain) = openWithHead(message, key), h[3].text == "application/x.bitwarden.cbor-padded", h[-80002].int == 2, h[-80001].int == 1,
              let v = unpad(plain).flatMap({ Cbor($0) }), v["version"].text == "1" else { return nil }
        return v["content"]
    }

    private static func gcm(_ key: Data, _ iv: Data, _ data: Data, _ aad: Data) -> Data? {
        guard iv.count == 12, data.count >= 16, let nonce = try? AES.GCM.Nonce(data: iv),
              let box = try? AES.GCM.SealedBox(nonce: nonce, ciphertext: data.dropLast(16), tag: data.suffix(16)) else { return nil }
        return try? AES.GCM.open(box, using: SymmetricKey(data: key), authenticating: aad)
    }

    /// XAES-256-GCM (C2SP): a key of its own for every message, made of the first half of
    /// the 24 bytes of the nonce; then AES-256-GCM with the second half.
    private static func xaes(_ key: Data, _ iv: Data, _ data: Data, _ aad: Data) -> Data? {
        guard iv.count == 24 else { return nil }
        let k = [UInt8](key)
        func block(_ b: [UInt8]) -> [UInt8]? {
            var out = [UInt8](repeating: 0, count: 16)
            var n = 0
            let status = CCCrypt(CCOperation(kCCEncrypt), CCAlgorithm(kCCAlgorithmAES), CCOptions(kCCOptionECBMode), k, k.count, nil, b, 16, &out, 16, &n)
            return Int(status) == kCCSuccess && n == 16 ? out : nil
        }
        guard let l = block([UInt8](repeating: 0, count: 16)) else { return nil }
        var k1 = (0..<16).map { l[$0] << 1 | ($0 < 15 ? l[$0 + 1] >> 7 : 0) }
        if l[0] >> 7 == 1 { k1[15] ^= 0x87 }
        func half(_ n: UInt8) -> [UInt8]? { block(zip([0, n, 0x58, 0] + [UInt8](iv.prefix(12)), k1).map { $0 ^ $1 }) }
        guard let a = half(1), let b = half(2) else { return nil }
        return gcm(Data(a + b), Data(iv.suffix(12)), data, aad)
    }
}
