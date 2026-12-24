//! A very small HTTP/1.1 client for the sync server.
//!
//! - `https://…`: TLS with the usual check of the certificate (name, validity, a
//!   publicly trusted issuer) – for the home network and for anything else that is
//!   not a private tunnel. A certificate that doesn't hold ends the request; there is
//!   no "continue anyway".
//! - `http://…`: plain, as before. Meant for a Tailscale address only, where the
//!   connection is already encrypted (WireGuard).
//!
//! Either way the data itself is end-to-end encrypted before it leaves the device.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// Where a server address points.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub prefix: String,
}

impl Address {
    /// "host:port" for the Host header and for messages; IPv6 in brackets.
    fn authority(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }
}

/// Splits "https://host:port/prefix" (or http://…, or a bare host) into its parts.
/// Without a port: 443 for https, 8787 (the server's own) otherwise.
pub fn parse_url(url: &str) -> Result<Address, String> {
    let u = url.trim();
    let (tls, rest) = match (u.strip_prefix("https://"), u.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (_, Some(r)) => (false, r),
        _ if u.contains("://") => return Err(t!("Die Server-Adresse beginnt mit https:// oder http://.", "The server address starts with https:// or http://.").into()),
        _ => (false, u),
    };
    let (hostport, prefix) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    if hostport.is_empty() {
        return Err(t!("Die Server-Adresse fehlt.", "The server address is missing.").into());
    }
    let standard = if tls { 443 } else { 8787 };
    let port_of = |p: &str| p.parse::<u16>().map_err(|_| t!("Ungültiger Port", "Invalid port").to_string());
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        // IPv6 in brackets, with or without a port.
        let (h, after) = inner.split_once(']').ok_or(t!("Die Server-Adresse ist unvollständig (] fehlt).", "The server address is incomplete (] missing)."))?;
        match after.strip_prefix(':') {
            Some(p) => (h.to_string(), port_of(p)?),
            None if after.is_empty() => (h.to_string(), standard),
            None => return Err(t!("Ungültiger Port", "Invalid port").into()),
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h.to_string(), port_of(p)?),
            _ => (hostport.to_string(), standard),
        }
    };
    if host.is_empty() {
        return Err(t!("Die Server-Adresse fehlt.", "The server address is missing.").into());
    }
    Ok(Address { tls, host, port, prefix })
}

/// True if the address sends everything in the clear over a network that is not a
/// private tunnel: plain http to anything but a Tailscale address (100.64.0.0/10,
/// *.ts.net) or this computer. The settings say so next to the address.
pub fn plain_outside_a_tunnel(url: &str) -> bool {
    let Ok(a) = parse_url(url) else { return false };
    if a.tls {
        return false;
    }
    let h = a.host.to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".ts.net") {
        return false;
    }
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => !(ip.is_loopback() || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64)),
        // Tailscale's IPv6 range fd7a:115c:a1e0::/48.
        Ok(std::net::IpAddr::V6(ip)) => !(ip.is_loopback() || ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]),
        // A bare name (MagicDNS "nas") can't be told apart from a name in the home
        // network: counted as outside, the hint is only a hint.
        Err(_) => true,
    }
}

/// Time allowed to reach the sync server: 5 s.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(5000);

/// The access key may only hold printable ASCII: anything else (an invisible character
/// from pasting, a placeholder dot) cannot go into the header – and the library's own
/// message ("authorization header is not a string") says nothing to the person.
pub const BAD_TOKEN: &str = "Der Zugangsschlüssel enthält ungültige Zeichen – bitte unter „Adresse oder Zugangsschlüssel ändern“ neu einfügen.";

pub fn check_token(token: &str) -> Result<(), String> {
    if token.bytes().all(|b| b.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(crate::i18n::tr(BAD_TOKEN).into())
    }
}

pub fn request(method: &str, url: &str, path: &str, token: &str, body: Option<&[u8]>, wait: Duration) -> Result<Reply, String> {
    check_token(token)?;
    let a = parse_url(url)?;
    if a.tls {
        return request_tls(method, &a, path, token, body, wait, None);
    }
    let prefix = &a.prefix;
    let host_header = a.authority();
    let mut s = connect(&a)?;
    let _ = s.set_read_timeout(Some(wait + Duration::from_secs(15)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    let body = body.unwrap_or(&[]);
    let head = format!(
        "{method} {prefix}{path} HTTP/1.1\r\nHost: {host_header}\r\nAuthorization: Bearer {token}\r\n\
         User-Agent: SSH-Commander/{}\r\nAccept: application/json\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION"),
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| tf!("Senden fehlgeschlagen: {e}", "Send failed: {e}"))?;
    // Read until the announced length has arrived; don't rely on the server closing.
    let mut raw = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = s.read(&mut buf).map_err(|e| tf!("Keine Antwort vom Server: {e}", "No response from server: {e}"))?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok());
            if let Some(len) = length {
                if raw.len() >= split + 4 + len {
                    break;
                }
            } else if head.contains("transfer-encoding: chunked") && raw.ends_with(b"0\r\n\r\n") {
                break;
            }
        }
    }
    parse_reply(&raw)
}

/// Opens the TCP connection; says in plain words why not.
fn connect(a: &Address) -> Result<TcpStream, String> {
    let host = &a.host;
    let addr = (host.as_str(), a.port)
        .to_socket_addrs()
        .map_err(|_| tf!("Server „{host}“ nicht gefunden – im Heimnetz oder über Tailscale verbunden?", "Server “{host}” not found – connected to the home network or via Tailscale?"))?
        .next()
        .ok_or_else(|| tf!("Server „{host}“ nicht gefunden", "Server “{host}” not found"))?;
    // 5 s to connect, the same as the iPhone/iPad app.
    TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| unreachable(host, a.port, &addr, &e))
}

/// The same request over TLS. The certificate is checked the regular way: it must be
/// for this name, be valid now and come from a publicly trusted issuer (the roots that
/// ship with the app, as browsers carry them). `roots`: only tests bring their own.
fn request_tls(
    method: &str,
    a: &Address,
    path: &str,
    token: &str,
    body: Option<&[u8]>,
    wait: Duration,
    roots: Option<Vec<ureq::tls::Certificate<'static>>>,
) -> Result<Reply, String> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let mut tls = TlsConfig::builder().provider(TlsProvider::Rustls);
    if let Some(r) = roots {
        tls = tls.root_certs(RootCerts::new_with_certs(&r));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_send_request(Some(Duration::from_secs(30)))
        .timeout_send_body(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(wait + Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .proxy(None)
        .build()
        .into();
    let full = format!("https://{}{}{}", a.authority(), a.prefix, path);
    let request = || {
        ureq::http::Request::builder()
            .method(method)
            .uri(&full)
            .header("Authorization", format!("Bearer {token}"))
            .header("User-Agent", format!("SSH-Commander/{}", env!("CARGO_PKG_VERSION")))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
    };
    let sent = match body {
        Some(b) => request().body(b).map_err(|e| e.to_string()).and_then(|r| agent.run(r).map_err(|e| tls_error(a, e))),
        None => request().body(()).map_err(|e| e.to_string()).and_then(|r| agent.run(r).map_err(|e| tls_error(a, e))),
    };
    let mut resp = sent?;
    let status = resp.status().as_u16();
    let mut out = Vec::new();
    // The vault with keys is a few hundred KiB; 64 MiB is the server's own limit and more.
    resp.body_mut().as_reader().take(64 << 20).read_to_end(&mut out).map_err(|e| tf!("Keine Antwort vom Server: {e}", "No response from server: {e}"))?;
    Ok(Reply { status, body: out })
}

/// Why the TLS request failed, in plain words.
pub(crate) fn tls_error(a: &Address, e: ureq::Error) -> String {
    use ureq::Error as E;
    let host = &a.host;
    match e {
        // Not reached at all: the same words as without TLS (and the Mac's hint).
        E::Io(_) | E::ConnectionFailed | E::HostNotFound | E::Timeout(ureq::Timeout::Connect) | E::Timeout(ureq::Timeout::Resolve) => {
            match connect(a) {
                Err(why) => why,
                // Reached, so it was the handshake (rustls' refusal arrives as an I/O error).
                Ok(_) => certificate_text(host, &e.to_string()),
            }
        }
        E::Timeout(_) => tf!("Keine Antwort vom Server {}: Zeitüberschreitung", "No response from server {}: timeout", a.authority()),
        E::Rustls(r) => certificate_text(host, &r.to_string()),
        E::Tls(t) => certificate_text(host, t),
        other => format!("Server {}: {other}", a.authority()),
    }
}

/// A certificate that doesn't hold is the end of the request – and the text says which
/// way it doesn't, because the cure differs.
fn certificate_text(host: &str, why: &str) -> String {
    let w = why.to_ascii_lowercase();
    let what = if w.contains("notvalidforname") || w.contains("not valid for name") {
        t!("es ist nicht auf diesen Namen ausgestellt (Adresse mit dem Namen aus dem Zertifikat eintragen, nicht mit der IP)", "it was not issued for this name (enter the address using the name from the certificate, not the IP)")
    } else if w.contains("expired") {
        t!("es ist abgelaufen", "it has expired")
    } else if w.contains("notvalidyet") || w.contains("not valid yet") {
        t!("es gilt noch nicht (stimmt die Uhr dieses Rechners?)", "it is not valid yet (is this computer's clock correct?)")
    } else if w.contains("unknownissuer") || w.contains("unknown issuer") || w.contains("selfsigned") || w.contains("self signed") || w.contains("self-signed") {
        t!("der Aussteller ist nicht allgemein anerkannt (selbst ausgestellt?)", "the issuer is not generally trusted (self-signed?)")
    } else if w.contains("invalidcertificate") || w.contains("invalid peer certificate") || w.contains("certificate") {
        t!("es hält der Prüfung nicht stand", "it fails validation")
    } else {
        return tf!("Die verschlüsselte Verbindung zu „{host}“ kam nicht zustande – spricht der Server dort HTTPS? ({why})", "The encrypted connection to “{host}” could not be established – does the server speak HTTPS there? ({why})");
    };
    tf!("Das Zertifikat von „{host}“ wird nicht anerkannt: {what}. Es wird nichts übertragen. ({why})", "The certificate of “{host}” is not recognized: {what}. Nothing is transferred. ({why})")
}

fn parse_reply(raw: &[u8]) -> Result<Reply, String> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or(t!("Unvollständige Antwort vom Server", "Incomplete response from the server"))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or(t!("Unverständliche Antwort vom Server", "Unintelligible response from the server"))?;
    let mut chunked = false;
    let mut length: Option<usize> = None;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
            if k == "transfer-encoding" && v.contains("chunked") {
                chunked = true;
            }
            if k == "content-length" {
                length = v.parse().ok();
            }
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if chunked {
        body = dechunk(&body)?;
    } else if let Some(n) = length {
        body.truncate(n);
    }
    Ok(Reply { status, body })
}

fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let line_end = b.windows(2).position(|w| w == b"\r\n").ok_or(t!("Defekte Antwort", "Corrupt response"))?;
        let size_text = String::from_utf8_lossy(&b[..line_end]);
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| t!("Defekte Antwort", "Corrupt response"))?;
        b = &b[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if b.len() < size {
            return Err(t!("Defekte Antwort", "Corrupt response").into());
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..).unwrap_or(&[]);
    }
}

/// Turns a server reply into a German error message for the person.
pub fn explain(r: &Reply) -> String {
    match r.status {
        401 => t!("Der Zugangsschlüssel stimmt nicht.", "The access key is incorrect.").into(),
        404 => t!("Diese Adresse gehört zu keinem Sync-Server von Remotes! Commander.", "This address does not belong to any Remotes! Commander sync server.").into(),
        413 => t!("Die Daten sind zu groß für den Server.", "The data is too large for the server.").into(),
        s => r.json()["error"].as_str().map(|e| format!("Server: {e}")).unwrap_or_else(|| tf!("Server antwortet mit Fehler {s}", "Server responded with error {s}")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn urls() {
        let a = |tls, host: &str, port, prefix: &str| super::Address { tls, host: host.into(), port, prefix: prefix.into() };
        assert_eq!(super::parse_url("http://ssh-commander:8787").unwrap(), a(false, "ssh-commander", 8787, ""));
        assert_eq!(super::parse_url("100.64.1.2").unwrap(), a(false, "100.64.1.2", 8787, ""));
        assert_eq!(super::parse_url("http://box.tail1.ts.net:9000/sync/").unwrap().prefix, "/sync");
        // HTTPS: its own default port, a port of one's own, a path.
        assert_eq!(super::parse_url("https://sync.example.org").unwrap(), a(true, "sync.example.org", 443, ""));
        assert_eq!(super::parse_url(" https://sync.example.org:8443/rc/ ").unwrap(), a(true, "sync.example.org", 8443, "/rc"));
        assert_eq!(super::parse_url("https://[fd7a:115c:a1e0::1]:8443").unwrap(), a(true, "fd7a:115c:a1e0::1", 8443, ""));
        assert_eq!(super::parse_url("https://[::1]").unwrap().authority(), "[::1]:443");
        assert!(super::parse_url("ftp://x").is_err());
        assert!(super::parse_url("https://").is_err());
        assert!(super::parse_url("https://:8443").is_err());
    }

    #[test]
    fn plain_http_counts_as_open_outside_a_tunnel() {
        let open = super::plain_outside_a_tunnel;
        assert!(open("http://198.51.100.27:8797"));
        assert!(open("198.51.100.27:8797"));
        assert!(open("http://sync.fritz.box:8797"));
        assert!(!open("https://198.51.100.27:8797"));
        assert!(!open("https://sync.example.org"));
        assert!(!open("http://100.101.102.103:8797"), "Tailscale's range");
        assert!(!open("http://nas.tail1234.ts.net:8797"));
        assert!(!open("http://[fd7a:115c:a1e0::53]:8797"));
        assert!(!open("http://127.0.0.1:8797") && !open("http://localhost:8797"));
        assert!(open("http://100.128.0.1:8797"), "just outside 100.64.0.0/10");
        assert!(!open(""), "nothing entered: nothing to warn about");
    }

    #[test]
    fn replies() {
        let r = super::parse_reply(b"HTTP/1.1 409 Conflict\r\nContent-Length: 14\r\n\r\n{\"revision\":3}").unwrap();
        assert_eq!(r.status, 409);
        assert_eq!(r.json()["revision"], 3);
        let c = super::parse_reply(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n").unwrap();
        assert_eq!(c.body, b"Wikipedia");
    }
}

/// Why the server could not be reached, in plain words. On a Mac a server in the home
/// network that answers other programs but not this one is almost always macOS' "local
/// network" lock: the connection is turned away at once ("no route to host") – then the
/// text says where to allow it.
fn unreachable(host: &str, port: u16, addr: &std::net::SocketAddr, e: &std::io::Error) -> String {
    unreachable_text(host, port, addr, e, cfg!(target_os = "macos"))
}

fn unreachable_text(host: &str, port: u16, addr: &std::net::SocketAddr, e: &std::io::Error, mac: bool) -> String {
    use std::io::ErrorKind as K;
    let local = match addr.ip() {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
    };
    let no_route = e.kind() == K::HostUnreachable || e.raw_os_error() == Some(65);
    if mac && local && no_route {
        return tf!(
            "Server {host}:{port} nicht erreichbar – macOS lässt die App nicht ins lokale Netzwerk. \
             Freigeben unter Systemeinstellungen › Datenschutz & Sicherheit › Lokales Netzwerk › Remotes! Commander, \
             danach die App neu starten", "Server {host}:{port} not reachable – macOS is not letting the app access the local network. Allow it under System Settings › Privacy & Security › Local Network › Remotes! Commander, then restart the app"
        );
    }
    let why = match e.kind() {
        K::TimedOut | K::WouldBlock => t!("keine Antwort (Zeitüberschreitung)", "no response (timed out)").to_string(),
        K::ConnectionRefused => t!("abgelehnt – läuft der Server?", "refused – is the server running?").to_string(),
        K::HostUnreachable | K::NetworkUnreachable => t!("kein Weg dorthin (Netz nicht erreichbar)", "no route there (network unreachable)").to_string(),
        _ => e.to_string(),
    };
    tf!("Server {host}:{port} nicht erreichbar: {why}", "Server {host}:{port} not reachable: {why}")
}

#[cfg(test)]
mod unreachable_tests {
    use super::unreachable_text;
    use std::io::{Error, ErrorKind};

    #[test]
    fn the_local_network_lock_is_named() {
        let lan: std::net::SocketAddr = "192.168.1.27:8797".parse().unwrap();
        let far: std::net::SocketAddr = "203.0.113.147:8797".parse().unwrap();
        let no_route = Error::from_raw_os_error(65);
        let t = unreachable_text("192.168.1.27", 8797, &lan, &no_route, true);
        assert!(t.contains("Lokales Netzwerk") && t.contains("Datenschutz") && t.contains("nicht erreichbar"), "{t}");
        // Not on a Mac, not in the home network, or another reason: no such hint.
        assert!(!unreachable_text("192.168.1.27", 8797, &lan, &no_route, false).contains("Lokales Netzwerk"));
        assert!(!unreachable_text("vps", 8797, &far, &no_route, true).contains("Lokales Netzwerk"));
        let refused = Error::from(ErrorKind::ConnectionRefused);
        assert_eq!(unreachable_text("192.168.1.27", 8797, &lan, &refused, true), "Server 192.168.1.27:8797 nicht erreichbar: abgelehnt – läuft der Server?");
        assert!(unreachable_text("x", 1, &lan, &Error::from(ErrorKind::TimedOut), true).ends_with("keine Antwort (Zeitüberschreitung)"));
    }
}

/// The certificate check against a TLS server of our own on this machine.
#[cfg(test)]
mod tls_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Server {
        port: u16,
        /// Requests that got through the handshake and were read.
        requests: Arc<AtomicUsize>,
        cert: Vec<u8>,
    }

    /// Serves `/health` over TLS with a certificate for `names`, made on the spot.
    fn serve(names: &[&str]) -> Server {
        let made = rcgen::generate_simple_self_signed(names.iter().map(|n| n.to_string()).collect::<Vec<_>>()).unwrap();
        let cert = made.cert.der().to_vec();
        let key = rustls::pki_types::PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![rustls::pki_types::CertificateDer::from(cert.clone())], key)
            .unwrap();
        let config = Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let seen = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (config, seen) = (config.clone(), seen.clone());
                std::thread::spawn(move || {
                    let Ok(conn) = rustls::ServerConnection::new(config) else { return };
                    let mut tls = rustls::StreamOwned::new(conn, stream);
                    let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                    let split = loop {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                        if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i;
                        }
                    };
                    seen.fetch_add(1, Ordering::SeqCst);
                    let head = String::from_utf8_lossy(&got[..split]).to_ascii_lowercase();
                    let length = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                    while got.len() < split + 4 + length {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                    }
                    let (status, body) = if !head.contains("authorization: bearer geheim") {
                        ("401 Unauthorized", r#"{"error":"token"}"#.to_string())
                    } else if head.starts_with("get /rc/health ") {
                        ("200 OK", r#"{"name":"SSH Commander Sync"}"#.to_string())
                    } else if head.starts_with("put /rc/api/v1/vault ") {
                        ("200 OK", format!(r#"{{"revision":7,"bytes":{length}}}"#))
                    } else {
                        ("404 Not Found", "{}".to_string())
                    };
                    let _ = write!(tls, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        Server { port, requests, cert }
    }

    fn ask(s: &Server, method: &str, path: &str, body: Option<&[u8]>, trusted: Option<&[u8]>) -> Result<Reply, String> {
        let a = parse_url(&format!("https://127.0.0.1:{}/rc", s.port)).unwrap();
        let roots = trusted.map(|der| vec![ureq::tls::Certificate::from_der(der).to_owned()]);
        request_tls(method, &a, path, "geheim", body, Duration::from_secs(5), roots)
    }

    /// A certificate nobody vouches for: the request ends in the handshake. Nothing of
    /// it – not the address asked for, not the key – reaches the other side.
    #[test]
    fn a_certificate_of_ones_own_making_is_refused() {
        let s = serve(&["127.0.0.1"]);
        let e = ask(&s, "GET", "/health", None, None).err().expect("must not get through");
        assert!(e.contains("wird nicht anerkannt") && e.contains("Aussteller"), "{e}");
        assert!(e.contains("Es wird nichts übertragen"), "{e}");
        assert_eq!(s.requests.load(Ordering::SeqCst), 0, "no request was read by the server");
        // And through the front door (`request`), which never brings roots of its own.
        let e = request("GET", &format!("https://127.0.0.1:{}", s.port), "/health", "geheim", None, Duration::from_secs(5)).err().unwrap();
        assert!(e.contains("wird nicht anerkannt"), "{e}");
        assert_eq!(s.requests.load(Ordering::SeqCst), 0);
    }

    /// With an issuer that counts (here: handed in, standing for a public one) the same
    /// server is spoken to: status, body, key and a body sent along arrive.
    #[test]
    fn a_vouched_for_certificate_carries_the_request() {
        let s = serve(&["127.0.0.1"]);
        let r = ask(&s, "GET", "/health", None, Some(&s.cert)).unwrap();
        assert_eq!((r.status, r.json()["name"].as_str()), (200, Some("SSH Commander Sync")));
        let r = ask(&s, "PUT", "/api/v1/vault", Some(br#"{"data":"x"}"#), Some(&s.cert)).unwrap();
        assert_eq!((r.status, r.json()["revision"].as_u64(), r.json()["bytes"].as_u64()), (200, Some(7), Some(12)));
        // An error status is an answer, not a failure of the connection.
        let a = parse_url(&format!("https://127.0.0.1:{}/rc", s.port)).unwrap();
        let roots = Some(vec![ureq::tls::Certificate::from_der(&s.cert).to_owned()]);
        let r = request_tls("GET", &a, "/health", "falsch", None, Duration::from_secs(5), roots).unwrap();
        assert_eq!(r.status, 401);
        assert_eq!(explain(&r), "Der Zugangsschlüssel stimmt nicht.");
        assert_eq!(s.requests.load(Ordering::SeqCst), 3);
    }

    /// The right issuer, but the certificate is for somebody else: refused, and the text
    /// says it is the name.
    #[test]
    fn a_certificate_for_another_name_is_refused() {
        let s = serve(&["anderswo.example"]);
        let e = ask(&s, "GET", "/health", None, Some(&s.cert)).err().expect("must not get through");
        assert!(e.contains("nicht auf diesen Namen ausgestellt"), "{e}");
        assert_eq!(s.requests.load(Ordering::SeqCst), 0);
    }

    /// https was asked for and the server speaks plain http: no falling back.
    #[test]
    fn https_never_falls_back_to_plain_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = got.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                seen.lock().unwrap().extend_from_slice(&buf[..n]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });
        let e = request("GET", &format!("https://127.0.0.1:{port}"), "/health", "geheim", None, Duration::from_secs(5)).err().expect("no plain answer is taken");
        assert!(e.contains("kam nicht zustande") || e.contains("wird nicht anerkannt"), "{e}");
        let sent = got.lock().unwrap().clone();
        assert!(!sent.windows(6).any(|w| w == b"geheim"), "the key never travels in the clear");
        assert!(!sent.starts_with(b"GET "), "no plain request was sent");
    }

    /// By hand, against a real server with a publicly issued certificate:
    /// `RC_TLS_PROBE=https://name cargo test real_public -- --ignored --nocapture`.
    /// Shows that the roots shipped with the app accept it (any HTTP status counts).
    #[test]
    #[ignore]
    fn a_real_public_certificate_is_accepted() {
        let url = std::env::var("RC_TLS_PROBE").expect("RC_TLS_PROBE=https://…");
        let r = request("GET", &url, "/health", "probe", None, Duration::from_secs(5)).unwrap();
        println!("{url}: HTTP {}", r.status);
    }

    #[test]
    fn nobody_listening_reads_as_before() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = request("GET", &format!("https://127.0.0.1:{port}"), "/health", "geheim", None, Duration::from_secs(5)).err().unwrap();
        assert_eq!(e, format!("Server 127.0.0.1:{port} nicht erreichbar: abgelehnt – läuft der Server?"));
    }

    #[test]
    fn a_key_with_foreign_characters_is_named_plainly() {
        assert!(check_token("abcDEF123-_.~").is_ok());
        for bad in ["abc\u{200b}def", "•••••", "abc def", "abc\u{a0}", "äbc"] {
            assert_eq!(check_token(bad).unwrap_err(), BAD_TOKEN);
        }
        assert_eq!(request("GET", "http://127.0.0.1:9/", "/health", "ab\u{200b}c", None, Duration::from_millis(100)).err().unwrap(), BAD_TOKEN);
    }
}
