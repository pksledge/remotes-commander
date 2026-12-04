import CryptoKit
import Foundation
import Security

/// The certificates of web pages that bring their own (Proxmox, PBS, routers), as this
/// device first saw them: "https://host:port" → SHA-256 of the certificate. Kept per
/// device, like SSH's known hosts, and not synced: each device sees for itself.
///
/// The exception for such a page counts for that page only (same host and port), and
/// only for the certificate remembered for it. Another certificate is not accepted;
/// the page isn't loaded and the person is asked. (The same rule as `cert_verdict` in
/// the Windows app.)
enum WebCerts {
    enum Verdict: Equatable {
        /// Not the stored page, or the page isn't allowed its own certificate.
        case notOurs
        /// The stored page, seen for the first time: accept and remember.
        case remember
        /// The stored page with the certificate remembered for it.
        case known
        /// The stored page with another certificate: don't load, ask.
        case changed
    }

    private static let key = "rc.webCerts"

    /// Host and port of an https address; nil for anything else.
    static func place(of address: String) -> (host: String, port: Int)? {
        guard let u = URL(string: address), u.scheme?.lowercased() == "https", let h = u.host, !h.isEmpty else { return nil }
        return (h.lowercased(), u.port ?? 443)
    }

    static func verdict(stored: (host: String, port: Int)?, ownCertificate: Bool, host: String, port: Int, fingerprint: String, known: String?) -> Verdict {
        guard ownCertificate, !fingerprint.isEmpty, let stored, stored.host == host.lowercased(), stored.port == port else { return .notOurs }
        guard let known else { return .remember }
        return known.lowercased() == fingerprint.lowercased() ? .known : .changed
    }

    static func id(host: String, port: Int) -> String {
        "https://\(host.lowercased()):\(port)"
    }

    static func known(host: String, port: Int) -> String? {
        (UserDefaults.standard.dictionary(forKey: key) as? [String: String])?[id(host: host, port: port)]
    }

    static func remember(_ fingerprint: String, host: String, port: Int) {
        var all = (UserDefaults.standard.dictionary(forKey: key) as? [String: String]) ?? [:]
        all[id(host: host, port: port)] = fingerprint.lowercased()
        UserDefaults.standard.set(all, forKey: key)
    }

    /// SHA-256 of the server's own certificate (the first of the chain), in hex.
    static func fingerprint(of trust: SecTrust) -> String? {
        guard let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate], let leaf = chain.first else { return nil }
        let der = SecCertificateCopyData(leaf) as Data
        return SHA256.hash(data: der).map { String(format: "%02x", $0) }.joined()
    }

    /// A fingerprint in groups of four, easier to compare by eye.
    static func groups(_ hex: String) -> String {
        var out: [String] = []
        var rest = Substring(hex)
        while !rest.isEmpty {
            out.append(String(rest.prefix(4)))
            rest = rest.dropFirst(4)
        }
        return out.joined(separator: " ")
    }
}
