//! Connection state and failure reasons (RustDesk's own messages), plus a
//! check that the ID and relay servers answer on their ports.

use crate::config::{Config, ServerAddr};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Own choice for the quick reachability check.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(3000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnKind {
    DirectEncrypted,
    RelayEncrypted,
    DirectPlain,
    RelayPlain,
}

impl ConnKind {
    pub fn text(self) -> &'static str {
        match self {
            ConnKind::DirectEncrypted => "Direkte und verschlüsselte Verbindung",
            ConnKind::RelayEncrypted => "Relay und verschlüsselte Verbindung",
            ConnKind::DirectPlain => "Direkte und unverschlüsselte Verbindung",
            ConnKind::RelayPlain => "Relay und unverschlüsselte Verbindung",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    IdNotExist,
    RendezvousFailed,
    Offline,
    KeyMismatch,
    KeyOveruse,
    Timeout,
    RelayFailed,
    DirectFailed,
    WrongPassword,
    /// The `key` setting is not a valid public key.
    BadKey,
    /// The server's key exchange was malformed.
    Handshake,
    /// A reason the server or peer sent as text.
    Other(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::IdNotExist => "Diese ID existiert nicht.",
            Failure::RendezvousFailed => "Verbindung zum Rendezvous-Server fehlgeschlagen",
            Failure::Offline => "Entfernter Desktop ist offline.",
            Failure::KeyMismatch => "Schlüssel stimmen nicht überein.",
            Failure::KeyOveruse => "Schlüssel wird zu oft benutzt.",
            Failure::Timeout => "Zeitüberschreitung",
            Failure::RelayFailed => "Verbindung zum Relay-Server ist fehlgeschlagen",
            Failure::DirectFailed => "Direkte Verbindung zum entfernten Desktop ist fehlgeschlagen",
            Failure::WrongPassword => "Falsches Passwort",
            Failure::BadKey => "Der eingetragene Server-Schlüssel ist ungültig.",
            Failure::Handshake => "Schlüsseltausch mit dem Server fehlgeschlagen",
            Failure::Other(s) => return s.clone(),
        }
        .to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Connecting,
    /// The relay is joined; waiting for the peer.
    Relaying,
    /// The peer answered over the relay; `verified` when its identity checked out.
    PeerReached { verified: bool },
    WaitingForPassword,
    LoggingIn,
    Connected(ConnKind),
    Failed(Failure),
    Closed,
}

impl State {
    pub fn text(&self) -> String {
        match self {
            State::Idle => "Bereit".into(),
            State::Connecting => "Verbindung wird hergestellt …".into(),
            State::Relaying => "Relay steht, warte auf die Gegenstelle …".into(),
            State::PeerReached { verified: true } => "Gegenstelle erreicht, Identität geprüft".into(),
            State::PeerReached { verified: false } => "Gegenstelle erreicht (Identität nicht geprüft)".into(),
            State::WaitingForPassword => "Passwort erforderlich".into(),
            State::LoggingIn => "Anmelden …".into(),
            State::Connected(k) => k.text().into(),
            State::Failed(f) => f.text().into(),
            State::Closed => "Getrennt".into(),
        }
    }
}

/// One connection to a peer; the host program drives it with events.
#[derive(Clone, Debug)]
pub struct Session {
    pub peer_id: String,
    pub state: State,
    pub log: Vec<String>,
}

impl Session {
    pub fn new(peer_id: &str) -> Self {
        Self { peer_id: peer_id.to_string(), state: State::Idle, log: Vec::new() }
    }

    pub fn set(&mut self, s: State) {
        self.log.push(s.text());
        self.state = s;
    }

    pub fn start(&mut self) {
        self.set(State::Connecting);
    }

    /// Server's answer to the connect request.
    pub fn on_server_answer(&mut self, result: Result<ConnKind, Failure>) {
        match result {
            Ok(_) => self.set(State::WaitingForPassword),
            Err(f) => self.set(State::Failed(f)),
        }
    }

    pub fn on_password(&mut self, accepted: bool, kind: ConnKind) {
        self.set(State::LoggingIn);
        self.set(if accepted { State::Connected(kind) } else { State::Failed(Failure::WrongPassword) });
    }

    pub fn close(&mut self) {
        self.set(State::Closed);
    }
}

#[derive(Clone, Debug)]
pub struct ProbeResult {
    pub role: &'static str,
    pub addr: ServerAddr,
    pub ok: bool,
    pub millis: u128,
    pub detail: String,
}

fn probe(role: &'static str, addr: ServerAddr) -> ProbeResult {
    let t = Instant::now();
    let res = (addr.host.as_str(), addr.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())
        .and_then(|mut it| it.next().ok_or_else(|| "keine Adresse".to_string()))
        .and_then(|sa| TcpStream::connect_timeout(&sa, PROBE_TIMEOUT).map(|_| sa).map_err(|e| e.to_string()));
    let millis = t.elapsed().as_millis();
    match res {
        Ok(sa) => ProbeResult { role, addr, ok: true, millis, detail: format!("erreichbar ({sa})") },
        Err(e) => ProbeResult { role, addr, ok: false, millis, detail: e },
    }
}

/// TCP check of every ID server and the relay. Blocks up to the timeout per server.
pub fn probe_servers(cfg: &Config) -> Vec<ProbeResult> {
    let mut out: Vec<_> = cfg.rendezvous_servers().into_iter().map(|a| probe("ID-Server", a)).collect();
    out.push(probe("Relay-Server", cfg.relay_server()));
    out
}
