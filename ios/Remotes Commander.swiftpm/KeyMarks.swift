import CryptoKit
import Foundation

// Marks on SSH keys that every device follows (schema 8) – the same rules as
// src/keymarks.rs in the Windows/Mac app.
//
// The sync used to know keys only as "everything any device has": a key deleted on one
// device came back from the others. A mark says what is to become of a key, and it
// stays – also for a device that was offline for months:
//
// - retired ("veraltet"): done with. No device takes it in again, every device removes
//   its copy, it is no longer part of the shared keys. For good.
// - local: the key belongs to one device (`home`) and stays there; it isn't shared, and
//   the other devices remove their copy.
// - shared: a "local" taken back.
//
// A key is told by the fingerprint of its public part, never by its name.

struct KeyMark: Codable, Hashable {
    /// "SHA256:…" as `ssh-keygen -l` shows it.
    var fingerprint = ""
    /// The key's name where it was marked – for the person, not for matching.
    var name = ""
    /// `KeyMarks.retired`, `.local` or `.shared`.
    var state = ""
    /// With `local`: the id of the device the key stays on.
    var home = ""
    /// When it was marked (Unix seconds) and on which device (its name).
    var at: UInt64 = 0
    var by = ""

    init(fingerprint: String, name: String, state: String, home: String = "", at: UInt64, by: String) {
        self.fingerprint = fingerprint
        self.name = name
        self.state = state
        self.home = home
        self.at = at
        self.by = by
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        fingerprint = try c.decodeIfPresent(String.self, forKey: .fingerprint) ?? ""
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        state = try c.decodeIfPresent(String.self, forKey: .state) ?? ""
        home = try c.decodeIfPresent(String.self, forKey: .home) ?? ""
        at = try c.decodeIfPresent(UInt64.self, forKey: .at) ?? 0
        by = try c.decodeIfPresent(String.self, forKey: .by) ?? ""
    }
}

enum KeyMarks {
    static let retired = "retired"
    static let local = "local"
    static let shared = "shared"

    /// What a device does with a key.
    enum Verdict: Equatable {
        /// No mark, or shared again: synced as usual.
        case free
        /// Done with: not taken in, the copy here is removed.
        case retired
        /// Belongs to another device: not taken in, the copy here is removed.
        case elsewhere
        /// Belongs to this device: stays here, isn't given to the others.
        case homeHere

        var removesHere: Bool { self == .retired || self == .elsewhere }
    }

    /// The fingerprint of a public key line ("ssh-ed25519 AAAA… comment"); empty if the
    /// line isn't one.
    static func fingerprint(_ publicKey: String) -> String {
        let parts = publicKey.split(whereSeparator: { $0 == " " || $0 == "\t" || $0 == "\n" || $0 == "\r" })
        guard parts.count >= 2, let blob = Data(base64Encoded: String(parts[1])), blob.count >= 16 else { return "" }
        return "SHA256:" + Data(SHA256.hash(data: blob)).base64EncodedString().replacingOccurrences(of: "=", with: "")
    }

    /// "SHA256:" and the 43 characters of an unpadded base64 SHA-256.
    static func valid(_ fingerprint: String) -> Bool {
        guard fingerprint.hasPrefix("SHA256:") else { return false }
        let b = fingerprint.dropFirst(7).utf8
        return b.count == 43 && b.allSatisfy { ($0 >= 48 && $0 <= 57) || ($0 >= 65 && $0 <= 90) || ($0 >= 97 && $0 <= 122) || $0 == 43 || $0 == 47 }
    }

    /// Byte by byte, as the Windows/Mac app orders texts – so every device arrives at
    /// the same list in the same order.
    static func order(_ a: String, _ b: String) -> Int {
        if a.utf8.elementsEqual(b.utf8) { return 0 }
        return a.utf8.lexicographicallyPrecedes(b.utf8) ? -1 : 1
    }

    /// Which of two marks for the same key counts: retired is for good (the first one
    /// stays); otherwise the later decision.
    static func wins(_ a: KeyMark, over b: KeyMark) -> Bool {
        switch (a.state == retired, b.state == retired) {
        case (true, false): return true
        case (false, true): return false
        case (true, true):
            return a.at != b.at ? a.at < b.at : order(a.by, b.by) <= 0
        case (false, false):
            if a.at != b.at { return a.at > b.at }
            let s = order(a.state, b.state)
            return s != 0 ? s > 0 : order(a.home, b.home) >= 0
        }
    }

    /// A mark that says something. "Stays on one device" without saying which would
    /// take the key from every device, the one it belongs to included: that is no mark.
    static func inForce(_ m: KeyMark) -> Bool {
        m.state == retired || (m.state == local && !m.home.isEmpty)
    }

    /// Puts a mark in; the list stays sorted by fingerprint, one mark a key.
    static func set(_ marks: inout [KeyMark], _ mark: KeyMark) {
        guard valid(mark.fingerprint), !(mark.state == local && mark.home.isEmpty) else { return }
        if let i = marks.firstIndex(where: { $0.fingerprint == mark.fingerprint }) {
            if wins(mark, over: marks[i]) { marks[i] = mark }
        } else {
            marks.append(mark)
        }
        marks.sort { order($0.fingerprint, $1.fingerprint) < 0 }
    }

    /// The marks of two devices as one list. No "last synced state" is asked: a mark a
    /// device doesn't carry (an older app dropped it, the device was away) is not a
    /// decision against it.
    static func merge(_ a: [KeyMark], _ b: [KeyMark]) -> [KeyMark] {
        var out: [KeyMark] = []
        for m in a + b { set(&out, m) }
        return out
    }

    static func verdict(_ marks: [KeyMark], fingerprint: String, device: String) -> Verdict {
        guard !fingerprint.isEmpty, let m = marks.first(where: { $0.fingerprint == fingerprint && inForce($0) }) else { return .free }
        if m.state == retired { return .retired }
        return m.home == device ? .homeHere : .elsewhere
    }

    /// Whether the copy of a key on this device goes. A device that doesn't know who it
    /// is (the sync isn't set up) can't tell whether a key that stays on one device
    /// stays on this one: it keeps it.
    static func removesHere(_ marks: [KeyMark], fingerprint: String, device: String) -> Bool {
        switch verdict(marks, fingerprint: fingerprint, device: device) {
        case .retired: return true
        case .elsewhere: return !device.isEmpty
        case .free, .homeHere: return false
        }
    }

    /// Whether a mark keeps this key out of the shared keys (retired, or staying on one
    /// device). A key without its public part can only be told by its name.
    static func keptBack(_ marks: [KeyMark], name: String, publicKey: String) -> Bool {
        let fp = fingerprint(publicKey)
        if fp.isEmpty {
            return marks.contains { inForce($0) && $0.name == name }
        }
        return marks.contains { inForce($0) && $0.fingerprint == fp }
    }
}

/// The keys this device gives to the others, by fingerprint – per device, not synced.
/// Before there was a list, every key of the device was shared; at the first sync that
/// is written down as it was, and from then on only what is listed is shared.
enum KeyShare {
    private static let key = "rc.sharedKeys"

    static var list: [String]? {
        UserDefaults.standard.array(forKey: key) as? [String]
    }

    static func contains(_ fingerprint: String) -> Bool {
        list?.contains(fingerprint) ?? false
    }

    /// The first sync after an earlier build: what was shared then (everything).
    static func migrate(all fingerprints: [String]) {
        guard list == nil else { return }
        UserDefaults.standard.set(fingerprints.filter { !$0.isEmpty }, forKey: key)
    }

    static func set(_ fingerprint: String, on: Bool) {
        var all = list ?? []
        all.removeAll { $0 == fingerprint }
        if on { all.append(fingerprint) }
        UserDefaults.standard.set(all, forKey: key)
    }

    /// The keys that came from the shared storage are shared: they show as such here.
    static func note(_ fingerprints: [String]) {
        var all = list ?? []
        for f in fingerprints where !f.isEmpty && !all.contains(f) { all.append(f) }
        UserDefaults.standard.set(all, forKey: key)
    }

    /// What a mark keeps back is no longer on this device's list either.
    static func prune(_ marks: [KeyMark], device: String) {
        guard let all = list else { return }
        let kept = all.filter { KeyMarks.verdict(marks, fingerprint: $0, device: device) == .free }
        if kept.count != all.count { UserDefaults.standard.set(kept, forKey: key) }
    }
}
