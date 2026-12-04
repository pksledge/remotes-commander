//! Talking to the ID server and the relay: securing the TCP link with the
//! server's public key, asking which peers are online, and reaching a peer
//! through the relay.

use crate::codec::{is_timeout, FramedStream};
use crate::config::{Config, ServerAddr, RELAY_PORT};
use crate::messages::{decode, ConnType, Incoming, NatType, Outgoing, online_bits};
use crate::proto::{self, Writer};
use crate::session::Failure;
use base64::Engine;
use crypto_box::aead::{Aead, OsRng};
use crypto_box::{PublicKey, SalsaBox, SecretKey};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// From the public RustDesk source (reference).
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(18_000);
pub const READ_TIMEOUT: Duration = Duration::from_millis(18_000);
/// Own choice: how long to wait for the server to start the key exchange.
pub const KEY_EXCHANGE_WAIT: Duration = Duration::from_millis(3_000);
/// Own choice: how long to wait for the peer's first message over the relay.
pub const PEER_HELLO_WAIT: Duration = Duration::from_millis(10_000);
pub const CLIENT_VERSION: &str = "1.4.0";
pub const ONLINE_UNSUPPORTED: &str = "vom Server nicht beantwortet";

/// The server's ed25519 public key from the `key` option (base64, 32 bytes).
pub fn server_public_key(key: &str) -> Option<[u8; 32]> {
    base64::engine::general_purpose::STANDARD.decode(key.trim()).ok()?.try_into().ok()
}

/// Opens a libsodium-style signed message: 64-byte signature, then the content.
pub fn verify_signed(signed: &[u8], pk: &[u8; 32]) -> Option<Vec<u8>> {
    if signed.len() < 64 {
        return None;
    }
    let sig = Signature::from_bytes(signed[..64].try_into().ok()?);
    VerifyingKey::from_bytes(pk).ok()?.verify(&signed[64..], &sig).ok()?;
    Some(signed[64..].to_vec())
}

/// Reads an IdPk (id = 1, pk = 2) signed with `signer` and checks the id.
fn open_id_pk(signed: &[u8], signer: &[u8; 32], expect_id: &str) -> Option<[u8; 32]> {
    let body = verify_signed(signed, signer)?;
    let f = proto::parse(&body)?;
    (f.string(1) == expect_id).then_some(())?;
    f.bytes(2)?.try_into().ok()
}

/// Step trace on stderr when `RD_CORE_DEBUG` is set (never prints keys).
fn trace(msg: impl FnOnce() -> String) {
    if std::env::var_os("RD_CORE_DEBUG").is_some() {
        eprintln!("[rd_core] {}", msg());
    }
}

fn io_fail(e: io::Error) -> Failure {
    trace(|| format!("io error: {:?} {e}", e.kind()));
    if is_timeout(&e) {
        Failure::Timeout
    } else {
        Failure::RendezvousFailed
    }
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("system random source");
    b
}

pub fn new_uuid() -> String {
    let mut b = random_bytes::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// When the server holds a key it opens with a KeyExchange: its temporary
/// public key, signed with its long-term key. We check the signature, seal a
/// fresh session key to it and encrypt from then on. Returns a message that
/// arrived instead, if any.
pub fn secure_tcp(fs: &mut FramedStream, key: &str) -> Result<Option<Vec<u8>>, Failure> {
    if key.trim().is_empty() {
        return Ok(None);
    }
    let pk = server_public_key(key).ok_or(Failure::BadKey)?;
    let first = match fs.recv(KEY_EXCHANGE_WAIT) {
        Ok(b) => b,
        Err(e) if is_timeout(&e) => {
            trace(|| "no key exchange from server".into());
            return Ok(None);
        }
        Err(e) => return Err(io_fail(e)),
    };
    trace(|| format!("first frame: {} bytes, {:?}", first.len(), decode(&first).map(|m| kind(&m))));
    let Some(Incoming::KeyExchange(keys)) = decode(&first) else {
        return Ok(Some(first));
    };
    if keys.len() != 1 {
        return Err(Failure::Handshake);
    }
    let theirs: [u8; 32] = verify_signed(&keys[0], &pk)
        .ok_or(Failure::KeyMismatch)?
        .try_into()
        .map_err(|_| Failure::Handshake)?;
    let (our_pk, sealed, session_key) = seal_session_key(theirs)?;
    let reply = Outgoing::KeyExchange { keys: vec![our_pk, sealed] };
    fs.send(&reply.encode()).map_err(io_fail)?;
    fs.set_key(&session_key);
    trace(|| "key exchange done, link encrypted".into());
    Ok(None)
}

fn kind(m: &Incoming) -> String {
    match m {
        Incoming::KeyExchange(k) => format!("KeyExchange({} keys)", k.len()),
        Incoming::OnlineResponse(_) => "OnlineResponse".into(),
        Incoming::PunchHoleResponse(_) => "PunchHoleResponse".into(),
        Incoming::RelayResponse(_) => "RelayResponse".into(),
        Incoming::Other(t) => format!("Other({t})"),
    }
}

struct Rendezvous {
    fs: FramedStream,
    pending: Option<Vec<u8>>,
}

impl Rendezvous {
    fn open(cfg: &Config) -> Result<Self, Failure> {
        for server in cfg.rendezvous_servers() {
            match FramedStream::connect(&server, CONNECT_TIMEOUT) {
                Ok(mut fs) => {
                    trace(|| format!("connected to {server}"));
                    let pending = secure_tcp(&mut fs, cfg.key())?;
                    return Ok(Self { fs, pending });
                }
                Err(e) => trace(|| format!("connect {server} failed: {e}")),
            }
        }
        Err(Failure::RendezvousFailed)
    }

    fn send(&mut self, m: &Outgoing) -> Result<(), Failure> {
        self.fs.send(&m.encode()).map_err(io_fail)
    }

    fn next(&mut self, timeout: Duration) -> Result<Incoming, Failure> {
        loop {
            let b = match self.pending.take() {
                Some(b) => b,
                None => self.fs.recv(timeout).map_err(io_fail)?,
            };
            trace(|| format!("frame: {} bytes, {:?}", b.len(), decode(&b).map(|m| kind(&m))));
            match decode(&b) {
                Some(Incoming::KeyExchange(_)) | None => continue,
                Some(m) => return Ok(m),
            }
        }
    }
}

/// The ID this client names itself with in requests that carry one.
pub fn own_id() -> String {
    std::env::var("RD_CORE_ID").unwrap_or_else(|_| "rdcore01".into())
}

/// Asks the ID server which of `peers` are online.
pub fn online_states(cfg: &Config, peers: &[String]) -> Result<Vec<bool>, Failure> {
    let mut rv = Rendezvous::open(cfg)?;
    rv.send(&Outgoing::OnlineRequest { id: own_id(), peers: peers.to_vec() })?;
    loop {
        match rv.next(READ_TIMEOUT) {
            Ok(Incoming::OnlineResponse(states)) => return Ok(online_bits(&states, peers.len())),
            Ok(_) => {}
            // The free server closes the link instead of answering.
            Err(Failure::RendezvousFailed) => return Err(Failure::Other(ONLINE_UNSUPPORTED.into())),
            Err(f) => return Err(f),
        }
    }
}

/// A relay link to a peer, ready for the peer's own handshake.
pub struct RelayLink {
    pub stream: FramedStream,
    pub peer_id: String,
    /// The peer's long-term key, vouched for by the ID server (needs `key`).
    pub peer_pk: Option<[u8; 32]>,
    pub relay: ServerAddr,
    pub uuid: String,
    pub server_secured: bool,
    /// Straight to the peer, not through the relay (`relay` then names the peer's address).
    pub direct: bool,
}

/// How far the peer handshake got over the relay.
#[derive(Clone, Debug)]
pub struct PeerHello {
    /// The peer proved its identity with the key the server vouched for.
    pub verified: bool,
    /// The link to the peer is encrypted from here on.
    pub encrypted: bool,
    /// The peer's login challenge (salt, challenge): the next step is the password.
    pub login_challenge: Option<(String, String)>,
}

/// Fields of the peer-to-peer Message (public RustDesk source, reference).
mod peer_msg {
    pub const SIGNED_ID: u32 = 3;
    pub const PUBLIC_KEY: u32 = 4;
    pub const HASH: u32 = 9;
}

/// Seals a fresh session key to `their` temporary key; returns (our public key, sealed key, key).
fn seal_session_key(their: [u8; 32]) -> Result<(Vec<u8>, Vec<u8>, [u8; 32]), Failure> {
    let our_sk = SecretKey::generate(&mut OsRng);
    let key = random_bytes::<32>();
    let sealed = SalsaBox::new(&PublicKey::from(their), &our_sk)
        .encrypt(&Default::default(), &key[..])
        .map_err(|_| Failure::Handshake)?;
    Ok((our_sk.public_key().as_bytes().to_vec(), sealed, key))
}

/// Reaches `peer_id` through the relay: punch-hole request with relay forced,
/// wait for the peer's relay answer (asking for a relay explicitly if the peer
/// offers a direct path), check the peer's key and join the relay.
pub fn connect_relay(
    cfg: &Config,
    peer_id: &str,
    conn_type: ConnType,
    log: &mut dyn FnMut(String),
) -> Result<RelayLink, Failure> {
    log("Verbinde mit ID-Server …".into());
    let mut rv = Rendezvous::open(cfg)?;
    let server_secured = rv.fs.is_secured();
    log(if server_secured { "ID-Server: Schlüssel geprüft, Verbindung verschlüsselt" } else { "ID-Server: ohne Schlüssel" }.into());

    rv.send(&Outgoing::PunchHoleRequest {
        id: peer_id.into(),
        nat_type: NatType::Symmetric,
        licence_key: cfg.key().into(),
        conn_type,
        version: CLIENT_VERSION.into(),
        force_relay: true,
    })?;
    log("Anfrage an die Gegenstelle gesendet …".into());

    // Either the peer went straight to the relay (RelayResponse), or it
    // offered a direct path (PunchHoleResponse) and we ask for a relay ourselves.
    let (rr, signed_pk, uuid, asked_relay) = loop {
        match rv.next(READ_TIMEOUT)? {
            Incoming::PunchHoleResponse(ph) => {
                if ph.socket_addr.is_empty() {
                    if !ph.other_failure.is_empty() {
                        return Err(Failure::Other(ph.other_failure));
                    }
                    return Err(match ph.failure {
                        0 => Failure::IdNotExist,
                        2 => Failure::Offline,
                        3 => Failure::KeyMismatch,
                        4 => Failure::KeyOveruse,
                        _ => Failure::RendezvousFailed,
                    });
                }
                let relay = if ph.relay_server.is_empty() { cfg.relay_server().to_string() } else { ph.relay_server };
                log("Gegenstelle gefunden, fordere Relay an …".into());
                // The server answers once per link, so the relay request needs a new one.
                let uuid = new_uuid();
                // Ask for an encrypted session when the server vouched for the peer's key.
                let secure = !ph.pk.is_empty() && server_public_key(cfg.key()).is_some();
                let mut rv2 = Rendezvous::open(cfg)?;
                rv2.send(&Outgoing::RequestRelay {
                    id: peer_id.into(),
                    uuid: uuid.clone(),
                    relay_server: relay.clone(),
                    secure,
                    licence_key: cfg.key().into(),
                    conn_type,
                })?;
                let rr = loop {
                    if let Incoming::RelayResponse(rr) = rv2.next(READ_TIMEOUT)? {
                        break rr;
                    }
                };
                break (rr, ph.pk, Some(uuid), Some(relay));
            }
            Incoming::RelayResponse(rr) => break (rr, Vec::new(), None, None),
            _ => {}
        }
    };
    if !rr.refuse_reason.is_empty() {
        return Err(Failure::Other(rr.refuse_reason));
    }
    let uuid = if rr.uuid.is_empty() { uuid.unwrap_or_default() } else { rr.uuid.clone() };
    let signed_pk = if rr.pk.is_empty() { signed_pk } else { rr.pk.clone() };

    let peer_pk = match server_public_key(cfg.key()) {
        Some(spk) if !signed_pk.is_empty() => Some(open_id_pk(&signed_pk, &spk, peer_id).ok_or(Failure::KeyMismatch)?),
        _ => None,
    };
    if peer_pk.is_some() {
        log("Schlüssel der Gegenstelle vom Server bestätigt".into());
    }

    let relay_text = if rr.relay_server.is_empty() { asked_relay.unwrap_or_default() } else { rr.relay_server.clone() };
    let relay = ServerAddr::parse(&relay_text, RELAY_PORT).unwrap_or_else(|| cfg.relay_server());
    log(format!("Verbinde mit Relay {relay} …"));
    let mut stream = FramedStream::connect(&relay, CONNECT_TIMEOUT).map_err(|_| Failure::RelayFailed)?;
    stream
        .send(
            &Outgoing::RequestRelay {
                id: peer_id.into(),
                uuid: uuid.clone(),
                relay_server: String::new(),
                secure: false,
                licence_key: cfg.key().into(),
                conn_type,
            }
            .encode(),
        )
        .map_err(|_| Failure::RelayFailed)?;
    log("Relay steht, warte auf die Gegenstelle …".into());
    Ok(RelayLink { stream, peer_id: peer_id.into(), peer_pk, relay, uuid, server_secured, direct: false })
}

/// RustDesk's `AddrMangle`: a peer address as the ID server passes it on. IPv4 is
/// mixed with a time stamp; IPv6 is the 16 address bytes and the port.
pub fn decode_addr(bytes: &[u8]) -> Option<SocketAddr> {
    if bytes.len() > 16 {
        if bytes.len() != 18 {
            return None;
        }
        let port = u16::from_le_bytes([bytes[16], bytes[17]]);
        let ip: [u8; 16] = bytes[..16].try_into().ok()?;
        return Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), port));
    }
    if bytes.is_empty() {
        return None;
    }
    let mut padded = [0u8; 16];
    padded[..bytes.len()].copy_from_slice(bytes);
    let number = u128::from_le_bytes(padded);
    let tm = (number >> 17) & (u32::MAX as u128);
    let ip = ((number >> 49).checked_sub(tm)? as u32).to_le_bytes();
    let port = (number & 0xFF_FFFF).checked_sub(tm & 0xFFFF)?;
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(ip[0], ip[1], ip[2], ip[3])), port as u16);
    (addr.port() > 0 && !addr.ip().is_unspecified()).then_some(addr)
}

/// Opens TCP to the peer from the port the ID server saw us on (`local`), as
/// RustDesk does: the peer, told by the server, listens and at the same time
/// dials us from its side – in one network the connection is simply taken, behind
/// two routers the two attempts can meet in the middle.
fn dial_direct(peer: SocketAddr, local: Option<SocketAddr>, timeout: Duration) -> std::io::Result<TcpStream> {
    use socket2::{Domain, Socket, Type};
    let started = Instant::now();
    let mut last = std::io::Error::new(std::io::ErrorKind::TimedOut, "keine Antwort");
    // A refused attempt is repeated while there is time: the peer may not be listening yet.
    while started.elapsed() < timeout {
        let left = timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(100));
        let s = Socket::new(Domain::for_address(peer), Type::STREAM, None)?;
        if let Some(local) = local.filter(|l| l.is_ipv4() == peer.is_ipv4()) {
            s.set_reuse_address(true)?;
            #[cfg(unix)]
            s.set_reuse_port(true)?;
            let _ = s.bind(&local.into());
        }
        match s.connect_timeout(&peer.into(), left) {
            Ok(()) => return Ok(s.into()),
            Err(e) => {
                last = e;
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
    Err(last)
}

/// Like `connect_relay`, but first the way RustDesk takes itself: the peer is asked
/// for a direct connection and, when it offers one, reached straight – in the same
/// network over the LAN, without the detour through the relay server. Only when that
/// doesn't come about does it fall back to the relay, as `connect_relay` does.
pub fn connect_peer(
    cfg: &Config,
    peer_id: &str,
    conn_type: ConnType,
    log: &mut dyn FnMut(String),
) -> Result<RelayLink, Failure> {
    log("Verbinde mit ID-Server …".into());
    let mut rv = Rendezvous::open(cfg)?;
    let server_secured = rv.fs.is_secured();
    let local = rv.fs.local_addr().ok();
    rv.send(&Outgoing::PunchHoleRequest {
        id: peer_id.into(),
        nat_type: NatType::Asymmetric,
        licence_key: cfg.key().into(),
        conn_type,
        version: CLIENT_VERSION.into(),
        force_relay: false,
    })?;
    log("Frage die Gegenstelle nach einem direkten Weg …".into());
    loop {
        match rv.next(READ_TIMEOUT)? {
            Incoming::PunchHoleResponse(ph) => {
                if ph.socket_addr.is_empty() {
                    if !ph.other_failure.is_empty() {
                        return Err(Failure::Other(ph.other_failure));
                    }
                    return Err(match ph.failure {
                        0 => Failure::IdNotExist,
                        2 => Failure::Offline,
                        3 => Failure::KeyMismatch,
                        4 => Failure::KeyOveruse,
                        _ => Failure::RendezvousFailed,
                    });
                }
                let peer_pk = match server_public_key(cfg.key()) {
                    Some(spk) if !ph.pk.is_empty() => Some(open_id_pk(&ph.pk, &spk, peer_id).ok_or(Failure::KeyMismatch)?),
                    _ => None,
                };
                if let Some(addr) = decode_addr(&ph.socket_addr) {
                    log(format!("Gegenstelle gefunden{}, versuche direkt {addr} …", if ph.is_local { " (im selben Netz)" } else { "" }));
                    let wait = if ph.is_local { Duration::from_millis(1500) } else { Duration::from_millis(3000) };
                    match dial_direct(addr, local, wait).and_then(|t| FramedStream::from_tcp(t, CONNECT_TIMEOUT)) {
                        Ok(stream) => {
                            log("Direkte Verbindung steht, warte auf die Gegenstelle …".into());
                            if peer_pk.is_some() {
                                log("Schlüssel der Gegenstelle vom Server bestätigt".into());
                            }
                            let relay = ServerAddr { host: addr.ip().to_string(), port: addr.port() };
                            return Ok(RelayLink { stream, peer_id: peer_id.into(), peer_pk, relay, uuid: String::new(), server_secured, direct: true });
                        }
                        Err(e) => log(format!("Direkt kein Durchkommen ({e}) – nehme das Relay")),
                    }
                }
                drop(rv);
                return connect_relay(cfg, peer_id, conn_type, log);
            }
            // The peer chose the relay itself (its own network allows nothing else).
            Incoming::RelayResponse(_) => {
                drop(rv);
                log("Die Gegenstelle will das Relay".into());
                return connect_relay(cfg, peer_id, conn_type, log);
            }
            _ => {}
        }
    }
}

impl RelayLink {
    fn recv_peer(&mut self, timeout: Duration) -> Result<Vec<u8>, Failure> {
        let b = self.stream.recv(timeout).map_err(|e| if is_timeout(&e) { Failure::Timeout } else { Failure::RelayFailed })?;
        trace(|| {
            let shape = |b: &[u8]| {
                proto::parse(b).map(|f| f.0.iter().map(|(n, v)| match v {
                    proto::Value::Bytes(x) => format!("{n}:bytes[{}]", x.len()),
                    proto::Value::Varint(x) => format!("{n}:{x}"),
                    proto::Value::Fixed(_) => format!("{n}:fixed"),
                }).collect::<Vec<_>>())
            };
            let inner = proto::parse(&b).and_then(|f| f.0.first().and_then(|(_, v)| match v {
                proto::Value::Bytes(x) => shape(x),
                _ => None,
            }));
            format!("peer frame: {} bytes, fields {:?}, inner {:?}", b.len(), shape(&b), inner)
        });
        Ok(b)
    }

    /// Runs the peer handshake up to the login: the peer's signed ID is
    /// checked against the key the server vouched for, a session key is sealed
    /// to the peer's temporary key and the link is encrypted; then the peer's
    /// login challenge arrives. A peer asked for an unencrypted session skips
    /// straight to the challenge.
    pub fn await_peer(&mut self, timeout: Duration) -> Result<PeerHello, Failure> {
        let mut hello = PeerHello { verified: false, encrypted: false, login_challenge: None };
        for _ in 0..4 {
            let b = self.recv_peer(timeout)?;
            let Some(f) = proto::parse(&b) else { continue };
            if let Some(si) = f.bytes(peer_msg::SIGNED_ID) {
                let signed = proto::parse(si).map(|x| x.vec(1)).unwrap_or_default();
                let pk = self.peer_pk.ok_or(Failure::KeyMismatch)?;
                let theirs = open_id_pk(&signed, &pk, &self.peer_id).ok_or(Failure::KeyMismatch)?;
                hello.verified = true;
                let (our_pk, sealed, key) = seal_session_key(theirs)?;
                let mut inner = Writer::new();
                inner.bytes(1, &our_pk).bytes(2, &sealed);
                let mut msg = Writer::new();
                msg.always_bytes(peer_msg::PUBLIC_KEY, &inner.buf);
                self.stream.send(&msg.buf).map_err(|_| Failure::RelayFailed)?;
                self.stream.set_key(&key);
                hello.encrypted = true;
                trace(|| "peer verified, session encrypted".into());
            } else if let Some(h) = f.bytes(peer_msg::HASH) {
                let h = proto::parse(h).ok_or(Failure::Handshake)?;
                hello.login_challenge = Some((h.string(1), h.string(2)));
                return Ok(hello);
            }
        }
        Ok(hello)
    }
}

/// Reaches the peer and waits for its greeting: directly where that works, else
/// through the relay. A direct connection the peer then doesn't greet on is given up
/// for the relay as well. `RC_RUSTDESK_RELAY=1` takes the relay straight away.
pub fn reach_peer(
    cfg: &Config,
    peer_id: &str,
    conn_type: ConnType,
    wait: Duration,
    log: &mut dyn FnMut(String),
) -> Result<(RelayLink, PeerHello), Failure> {
    let relay_only = std::env::var("RC_RUSTDESK_RELAY").is_ok_and(|v| v == "1");
    let mut link = if relay_only { connect_relay(cfg, peer_id, conn_type, log)? } else { connect_peer(cfg, peer_id, conn_type, log)? };
    log("Gegenstelle erreicht, warte auf Antwort …".into());
    match link.await_peer(wait) {
        Ok(hello) => Ok((link, hello)),
        Err(f) if link.direct => {
            log(format!("Direkt keine Antwort ({}) – nehme das Relay", f.text()));
            let mut link = connect_relay(cfg, peer_id, conn_type, log)?;
            log("Gegenstelle erreicht, warte auf Antwort …".into());
            let hello = link.await_peer(wait)?;
            Ok((link, hello))
        }
        Err(f) => Err(f),
    }
}

#[cfg(test)]
mod direct_tests {
    use super::*;

    /// RustDesk's `AddrMangle::encode` (hbb_common), as the ID server applies it.
    fn encode(addr: SocketAddr, tm: u32) -> Vec<u8> {
        match addr {
            SocketAddr::V4(a) => {
                let tm = tm as u128;
                let ip = u32::from_le_bytes(a.ip().octets()) as u128;
                let v = ((ip + tm) << 49) | (tm << 17) | (a.port() as u128 + (tm & 0xFFFF));
                let b = v.to_le_bytes();
                let pad = b.iter().rev().take_while(|x| **x == 0).count();
                b[..16 - pad].to_vec()
            }
            SocketAddr::V6(a) => {
                let mut x = a.ip().octets().to_vec();
                x.extend_from_slice(&a.port().to_le_bytes());
                x
            }
        }
    }

    #[test]
    fn peer_addresses_come_back_as_the_server_sent_them() {
        for (addr, tm) in [("198.51.100.71:21118", 1_234_567u32), ("100.64.0.74:50211", u32::MAX), ("10.0.0.1:1", 0), ("[fd7a:115c:a1e0::1]:443", 9)] {
            let a: SocketAddr = addr.parse().unwrap();
            assert_eq!(decode_addr(&encode(a, tm)), Some(a), "{addr}");
        }
        assert_eq!(decode_addr(&[]), None);
        assert_eq!(decode_addr(&[1; 17]), None);
    }

    #[test]
    fn a_peer_that_listens_is_reached_from_a_taken_port() {
        // The port of an open connection (as the one to the ID server) is used again.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let rv = FramedStream::connect(&ServerAddr { host: "127.0.0.1".into(), port: server.local_addr().unwrap().port() }, Duration::from_secs(2)).unwrap();
        let local = rv.local_addr().unwrap();
        let peer = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = peer.local_addr().unwrap();
        let s = dial_direct(addr, Some(local), Duration::from_secs(2)).unwrap();
        let (_, from) = peer.accept().unwrap();
        assert_eq!(s.peer_addr().unwrap(), addr);
        #[cfg(unix)]
        assert_eq!(from.port(), local.port(), "the same port as towards the ID server");
        // Nobody there: it gives up in time.
        drop(peer);
        let t = Instant::now();
        assert!(dial_direct(addr, None, Duration::from_millis(600)).is_err());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
