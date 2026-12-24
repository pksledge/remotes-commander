import Foundation
import RDKernC

/// Argon2id from the Rust core: iOS has no function for it (Vaultwarden's master key).
public enum Argon2 {
    /// 32 bytes, or nil when the values don't fit the method.
    public static func id(password: Data, salt: Data, memoryKiB: UInt32, rounds: UInt32, lanes: UInt32) -> Data? {
        let (p, s) = ([UInt8](password), [UInt8](salt))
        var out = [UInt8](repeating: 0, count: 32)
        guard !p.isEmpty, !s.isEmpty else { return nil }
        return rdk_argon2id(p, p.count, s, s.count, memoryKiB, rounds, lanes, &out) ? Data(out) : nil
    }
}
