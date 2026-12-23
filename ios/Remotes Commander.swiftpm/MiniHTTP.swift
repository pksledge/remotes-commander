import Foundation
import Network

/// A very small HTTP/1.1 client for the sync server.
///
/// - `https://…`: TLS with the system's regular check of the certificate (name,
///   validity, an issuer the device trusts) – for the home network and anything else
///   that is not a private tunnel. A certificate that doesn't hold ends the request.
/// - `http://…`: a plain TCP connection, as before, meant for a Tailscale address
///   (Apple's URLSession refuses plain http to names like "ssh-commander"; inside a
///   Tailscale network the connection is already encrypted).
///
/// Either way the data itself is end-to-end encrypted before it leaves the device.
enum MiniHTTP {
    struct Reply {
        let status: Int
        let body: Data

        var json: [String: Any] {
            (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
        }
    }

    enum Failure: LocalizedError {
        case badURL(String), unreachable(String), certificate(String, String), handshake(String, Int32), timeout, broken

        /// The server could not be reached at all (as opposed to: it answered badly).
        var isOffline: Bool {
            switch self {
            case .unreachable, .timeout: return true
            default: return false
            }
        }

        var errorDescription: String? {
            switch self {
            case .badURL(let s): return s
            case .unreachable(let host): return tr("Server \(host) nicht erreichbar – im Heimnetz oder über Tailscale verbunden?", "Server \(host) not reachable – are you on the home network or connected via Tailscale?")
            case .certificate(let host, let why):
                return tr("Das Zertifikat von „\(host)“ wird nicht anerkannt: \(why). Es wird nichts übertragen.", "The certificate of “\(host)” is not trusted: \(why). Nothing is transmitted.")
            case .handshake(let host, let status):
                return tr("Die verschlüsselte Verbindung zu „\(host)“ kam nicht zustande – spricht der Server dort HTTPS, und stimmt der Name? (Fehler \(status)) Es wird nichts übertragen.", "The encrypted connection to “\(host)” could not be established – does the server speak HTTPS there, and is the name correct? (Error \(status)) Nothing is transmitted.")
            case .timeout: return tr("Der Server antwortet nicht.", "The server is not responding.")
            case .broken: return tr("Unverständliche Antwort vom Server.", "Unintelligible response from the server.")
            }
        }
    }

    /// Where a server address points.
    struct Address: Equatable {
        var tls: Bool
        var host: String
        var port: UInt16
        var prefix: String

        /// "host:port" for the Host header; IPv6 in brackets.
        var authority: String { host.contains(":") ? "[\(host)]:\(port)" : "\(host):\(port)" }
    }

    /// "https://host:port/prefix" (or http://…, or a bare host) → its parts. Without a
    /// port: 443 for https, otherwise the sync server's published port on the Docker host.
    static func parse(_ url: String) throws -> Address {
        var u = url.trimmingCharacters(in: .whitespaces)
        var tls = false
        if u.lowercased().hasPrefix("https://") {
            tls = true
            u = String(u.dropFirst(8))
        } else if u.lowercased().hasPrefix("http://") {
            u = String(u.dropFirst(7))
        } else if u.contains("://") {
            throw Failure.badURL(tr("Die Server-Adresse beginnt mit https:// oder http://.", "The server address starts with https:// or http://."))
        }
        var prefix = ""
        if let slash = u.firstIndex(of: "/") {
            prefix = String(u[slash...])
            while prefix.hasSuffix("/") { prefix.removeLast() }
            u = String(u[..<slash])
        }
        guard !u.isEmpty else { throw Failure.badURL(tr("Die Server-Adresse fehlt.", "The server address is missing.")) }
        var host = u
        var port: UInt16 = tls ? 443 : 8797
        if let colon = u.lastIndex(of: ":"), !u[..<colon].contains(":") || u.hasPrefix("[") {
            host = String(u[..<colon])
            guard let p = UInt16(u[u.index(after: colon)...]) else { throw Failure.badURL(tr("Ungültiger Port.", "Invalid port.")) }
            port = p
        }
        host = host.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        guard !host.isEmpty else { throw Failure.badURL(tr("Die Server-Adresse fehlt.", "The server address is missing.")) }
        return Address(tls: tls, host: host, port: port, prefix: prefix)
    }

    /// True if the address sends everything in the clear over a network that is not a
    /// private tunnel: plain http to anything but a Tailscale address (100.64.0.0/10,
    /// fd7a:115c:a1e0::/48, *.ts.net) or this device. The settings say so.
    static func plainOutsideATunnel(_ url: String) -> Bool {
        guard let a = try? parse(url), !a.tls else { return false }
        let h = a.host.lowercased()
        if h == "localhost" || h.hasSuffix(".ts.net") || h == "::1" { return false }
        if h.hasPrefix("fd7a:115c:a1e0:") { return false }
        let parts = h.split(separator: ".", omittingEmptySubsequences: false).map { UInt8($0) }
        if parts.count == 4, let a0 = parts[0], let a1 = parts[1], parts[2] != nil, parts[3] != nil {
            return !(a0 == 127 || (a0 == 100 && (a1 & 0xc0) == 64))
        }
        // A bare name can't be told apart from a name in the home network.
        return true
    }

    static func request(_ method: String, base: String, path: String, token: String,
                        body: Data? = nil, timeout: TimeInterval = 15) async throws -> Reply {
        let a = try parse(base)
        let payload = body ?? Data()
        var head = "\(method) \(a.prefix)\(path) HTTP/1.1\r\n"
        head += "Host: \(a.authority)\r\n"
        head += "Authorization: Bearer \(token)\r\n"
        let fassung = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
        head += "User-Agent: SSH-Commander-iOS/\(fassung)\r\nAccept: application/json\r\nContent-Type: application/json\r\n"
        head += "Content-Length: \(payload.count)\r\nConnection: close\r\n\r\n"
        let call = Call(address: a, request: Data(head.utf8) + payload, timeout: timeout)
        let raw = try await call.run()
        return try parseReply(raw)
    }

    /// What is wrong with the server's certificate, in plain words (Security's status
    /// codes); nil if the handshake failed for another reason.
    static func certificateText(_ status: OSStatus) -> String? {
        switch status {
        case errSSLHostNameMismatch, -67602:
            return tr("es ist nicht auf diesen Namen ausgestellt (Adresse mit dem Namen aus dem Zertifikat eintragen, nicht mit der IP)", "it was not issued for this name (enter the address using the name from the certificate, not the IP)")
        case errSSLCertExpired, errSSLPeerCertExpired, -67818: return tr("es ist abgelaufen", "it has expired")
        case errSSLCertNotYetValid, -67819: return tr("es gilt noch nicht (stimmt die Uhr dieses Geräts?)", "it is not valid yet (is this device's clock correct?)")
        case errSSLXCertChainInvalid, errSSLUnknownRootCert, errSSLNoRootCert, errSSLPeerUnknownCA, -67843:
            return tr("der Aussteller ist auf diesem Gerät nicht anerkannt (selbst ausgestellt?)", "the issuer is not trusted on this device (self-signed?)")
        case errSSLBadCert, errSSLPeerBadCert, errSSLPeerCertUnknown:
            return tr("es hält der Prüfung nicht stand (selbst ausgestellt, für einen anderen Namen oder beschädigt; Fehler \(status))", "it does not pass the check (self-signed, for another name or damaged; error \(status))")
        default:
            return nil
        }
    }

    static func parseReply(_ raw: Data) throws -> Reply {
        let bytes = [UInt8](raw)
        guard let split = headerEnd(bytes) else { throw Failure.broken }
        let head = String(decoding: bytes[..<split], as: UTF8.self)
        let lines = head.components(separatedBy: "\r\n")
        guard let first = lines.first, let status = Int(first.split(separator: " ").dropFirst().first ?? "") else {
            throw Failure.broken
        }
        var body = Data(bytes[(split + 4)...])
        var chunked = false
        for l in lines.dropFirst() {
            let parts = l.split(separator: ":", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces).lowercased() }
            guard parts.count == 2 else { continue }
            if parts[0] == "content-length", let n = Int(parts[1]), body.count > n { body = body.prefix(n) }
            if parts[0] == "transfer-encoding", parts[1].contains("chunked") { chunked = true }
        }
        if chunked { body = try dechunk(body) }
        return Reply(status: status, body: body)
    }

    static func headerEnd(_ b: [UInt8]) -> Int? {
        guard b.count >= 4 else { return nil }
        for i in 0...(b.count - 4) where b[i] == 13 && b[i + 1] == 10 && b[i + 2] == 13 && b[i + 3] == 10 {
            return i
        }
        return nil
    }

    private static func dechunk(_ d: Data) throws -> Data {
        var b = [UInt8](d)[...]
        var out = Data()
        while true {
            guard let lineEnd = b.indices.first(where: { $0 + 1 < b.endIndex && b[$0] == 13 && b[$0 + 1] == 10 }) else {
                throw Failure.broken
            }
            let sizeText = String(decoding: b[b.startIndex..<lineEnd], as: UTF8.self).split(separator: ";").first ?? ""
            guard let size = Int(sizeText.trimmingCharacters(in: .whitespaces), radix: 16) else { throw Failure.broken }
            b = b[(lineEnd + 2)...]
            if size == 0 { return out }
            guard b.count >= size else { throw Failure.broken }
            out.append(contentsOf: b.prefix(size))
            b = b.dropFirst(min(size + 2, b.count))
        }
    }

    /// One request on its own connection; resumes exactly once.
    private final class Call: @unchecked Sendable {
        let conn: NWConnection
        let request: Data
        let timeout: TimeInterval
        let host: String
        let queue = DispatchQueue(label: "sshc.http")
        var received = Data()
        var continuation: CheckedContinuation<Data, Error>?
        var finished = false

        init(address: Address, request: Data, timeout: TimeInterval) {
            let (host, port) = (address.host, address.port)
            self.host = host
            self.request = request
            self.timeout = timeout
            // 5 s to connect, the same as the Windows/Mac app.
            let tcp = NWProtocolTCP.Options()
            tcp.connectionTimeout = 5
            // With TLS: the system's own check – the chain up to a root this device
            // trusts, and the name. Nothing is replaced or loosened here.
            conn = NWConnection(host: NWEndpoint.Host(host), port: NWEndpoint.Port(rawValue: port) ?? 8797,
                                using: NWParameters(tls: address.tls ? NWProtocolTLS.Options() : nil, tcp: tcp))
        }

        func run() async throws -> Data {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<Data, Error>) in
                queue.async {
                    self.continuation = c
                    self.conn.stateUpdateHandler = { [weak self] state in
                        guard let self else { return }
                        switch state {
                        case .ready:
                            self.conn.send(content: self.request, completion: .contentProcessed { error in
                                if error != nil { self.finish(.failure(Failure.unreachable(self.host))) } else { self.receive() }
                            })
                        case .waiting(let error), .failed(let error):
                            if case .tls(let status) = error {
                                let why = MiniHTTP.certificateText(status)
                                self.finish(.failure(why.map { Failure.certificate(self.host, $0) } ?? Failure.handshake(self.host, status)))
                            } else {
                                self.finish(.failure(Failure.unreachable(self.host)))
                            }
                        default:
                            break
                        }
                    }
                    self.queue.asyncAfter(deadline: .now() + self.timeout + 10) {
                        self.finish(.failure(Failure.timeout))
                    }
                    self.conn.start(queue: self.queue)
                }
            }
        }

        private func receive() {
            conn.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) { [weak self] data, _, complete, error in
                guard let self else { return }
                if let data { self.received.append(data) }
                if self.isComplete() || complete {
                    self.finish(.success(self.received))
                } else if error != nil {
                    self.finish(.failure(Failure.broken))
                } else {
                    self.receive()
                }
            }
        }

        /// Done when the announced length has arrived (the server may keep the line open).
        private func isComplete() -> Bool {
            let b = [UInt8](received)
            guard let split = MiniHTTP.headerEnd(b) else { return false }
            let head = String(decoding: b[..<split], as: UTF8.self).lowercased()
            for line in head.components(separatedBy: "\r\n") where line.hasPrefix("content-length:") {
                if let n = Int(line.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) {
                    return b.count >= split + 4 + n
                }
            }
            return head.contains("transfer-encoding: chunked") && received.suffix(5) == Data("0\r\n\r\n".utf8)
        }

        private func finish(_ result: Result<Data, Error>) {
            guard !finished else { return }
            finished = true
            conn.cancel()
            continuation?.resume(with: result)
            continuation = nil
        }
    }

    /// German text for an error reply.
    static func explain(_ r: Reply) -> String {
        switch r.status {
        case 401: return tr("Der Zugangsschlüssel stimmt nicht.", "The access key is incorrect.")
        case 404: return tr("Diese Adresse gehört zu keinem Sync-Server von Remotes! Commander.", "This address does not belong to any Remotes! Commander sync server.")
        case 413: return tr("Die Daten sind zu groß für den Server.", "The data is too large for the server.")
        default: return (r.json["error"] as? String).map { "Server: \($0)" } ?? tr("Server antwortet mit Fehler \(r.status)", "Server responds with error \(r.status)")
        }
    }
}
