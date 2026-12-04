//! The rendezvous messages a controlling client exchanges with the ID server
//! and the relay, with their network encoding (RendezvousMessage oneof).
//! Message names and field numbers follow the public RustDesk source (AGPL-3.0;
//! 1.5.3, libs/hbb_common/protos/rendezvous.proto), see HERKUNFT.md.

use crate::proto::{self, Writer};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub mod tag {
    pub const PUNCH_HOLE_REQUEST: u32 = 8;
    pub const PUNCH_HOLE_RESPONSE: u32 = 11;
    pub const REQUEST_RELAY: u32 = 18;
    pub const RELAY_RESPONSE: u32 = 19;
    pub const ONLINE_REQUEST: u32 = 23;
    pub const ONLINE_RESPONSE: u32 = 24;
    pub const KEY_EXCHANGE: u32 = 25;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NatType {
    Unknown = 0,
    Asymmetric = 1,
    Symmetric = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnType {
    Default = 0,
    FileTransfer = 1,
    PortForward = 2,
    Rdp = 3,
}

#[derive(Clone, Debug)]
pub enum Outgoing {
    /// Ask the ID server to reach `id`.
    PunchHoleRequest {
        id: String,
        nat_type: NatType,
        licence_key: String,
        conn_type: ConnType,
        version: String,
        force_relay: bool,
    },
    /// To the ID server: ask for a relay. To the relay: join the pair `uuid`.
    RequestRelay {
        id: String,
        uuid: String,
        relay_server: String,
        secure: bool,
        licence_key: String,
        conn_type: ConnType,
    },
    /// Which of `peers` are online.
    OnlineRequest { id: String, peers: Vec<String> },
    KeyExchange { keys: Vec<Vec<u8>> },
}

impl Outgoing {
    pub fn name(&self) -> &'static str {
        match self {
            Self::PunchHoleRequest { .. } => "PunchHoleRequest",
            Self::RequestRelay { .. } => "RequestRelay",
            Self::OnlineRequest { .. } => "OnlineRequest",
            Self::KeyExchange { .. } => "KeyExchange",
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        let t = match self {
            Self::PunchHoleRequest { id, nat_type, licence_key, conn_type, version, force_relay } => {
                w.string(1, id)
                    .uint(2, *nat_type as u64)
                    .string(3, licence_key)
                    .uint(4, *conn_type as u64)
                    .string(6, version)
                    .bool(8, *force_relay);
                tag::PUNCH_HOLE_REQUEST
            }
            Self::RequestRelay { id, uuid, relay_server, secure, licence_key, conn_type } => {
                w.string(1, id)
                    .string(2, uuid)
                    .string(4, relay_server)
                    .bool(5, *secure)
                    .string(6, licence_key)
                    .uint(7, *conn_type as u64);
                tag::REQUEST_RELAY
            }
            Self::OnlineRequest { id, peers } => {
                w.string(1, id);
                for p in peers {
                    w.always_bytes(2, p.as_bytes());
                }
                tag::ONLINE_REQUEST
            }
            Self::KeyExchange { keys } => {
                for k in keys {
                    w.always_bytes(1, k);
                }
                tag::KEY_EXCHANGE
            }
        };
        let mut outer = Writer::new();
        outer.always_bytes(t, &w.buf);
        outer.buf
    }
}

#[derive(Clone, Debug, Default)]
pub struct PunchHoleResponse {
    pub socket_addr: Vec<u8>,
    pub pk: Vec<u8>,
    /// 0 ID does not exist, 2 offline, 3 key mismatch, 4 key overuse.
    pub failure: u64,
    pub relay_server: String,
    pub is_local: bool,
    pub other_failure: String,
}

#[derive(Clone, Debug, Default)]
pub struct RelayResponse {
    pub socket_addr: Vec<u8>,
    pub uuid: String,
    pub relay_server: String,
    /// The peer's public key, signed by the ID server.
    pub pk: Vec<u8>,
    pub refuse_reason: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub enum Incoming {
    KeyExchange(Vec<Vec<u8>>),
    OnlineResponse(Vec<u8>),
    PunchHoleResponse(PunchHoleResponse),
    RelayResponse(RelayResponse),
    Other(u32),
}

pub fn decode(b: &[u8]) -> Option<Incoming> {
    let outer = proto::parse(b)?;
    let (t, body) = outer.0.iter().rev().find_map(|(n, v)| match v {
        proto::Value::Bytes(x) => Some((*n, *x)),
        _ => None,
    })?;
    let f = proto::parse(body)?;
    Some(match t {
        tag::KEY_EXCHANGE => Incoming::KeyExchange(f.all_bytes(1).into_iter().map(<[u8]>::to_vec).collect()),
        tag::ONLINE_RESPONSE => Incoming::OnlineResponse(f.vec(1)),
        tag::PUNCH_HOLE_RESPONSE => Incoming::PunchHoleResponse(PunchHoleResponse {
            socket_addr: f.vec(1),
            pk: f.vec(2),
            failure: f.varint(3),
            relay_server: f.string(4),
            is_local: f.varint(6) != 0,
            other_failure: f.string(7),
        }),
        tag::RELAY_RESPONSE => Incoming::RelayResponse(RelayResponse {
            socket_addr: f.vec(1),
            uuid: f.string(2),
            relay_server: f.string(3),
            pk: f.vec(5),
            refuse_reason: f.string(6),
            version: f.string(7),
        }),
        other => Incoming::Other(other),
    })
}

/// Decodes the server's scrambled socket address (IPv4 mixed with a time
/// stamp; IPv6 as 16 address bytes plus a little-endian port).
pub fn decode_socket_addr(bytes: &[u8]) -> Option<SocketAddr> {
    if bytes.len() > 16 {
        if bytes.len() != 18 {
            return None;
        }
        let ip: [u8; 16] = bytes[..16].try_into().ok()?;
        let port = u16::from_le_bytes([bytes[16], bytes[17]]);
        return Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), port));
    }
    if bytes.is_empty() {
        return None;
    }
    let mut padded = [0u8; 16];
    padded[..bytes.len()].copy_from_slice(bytes);
    let number = u128::from_le_bytes(padded);
    let tm = (number >> 17) & (u32::MAX as u128);
    let ip = ((number >> 49).wrapping_sub(tm) as u32).to_le_bytes();
    let port = (number & 0xFF_FFFF).wrapping_sub(tm & 0xFFFF);
    Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port as u16))
}

/// The online flags of an OnlineResponse, one bit per asked peer, highest bit first.
pub fn online_bits(states: &[u8], count: usize) -> Vec<bool> {
    (0..count).map(|i| states.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_v4(ip: Ipv4Addr, port: u16, tm: u32) -> Vec<u8> {
        let tm = tm as u128;
        let ipn = u32::from_le_bytes(ip.octets()) as u128;
        let v = ((ipn + tm) << 49) | (tm << 17) | (port as u128 + (tm & 0xFFFF));
        let b = v.to_le_bytes();
        let n = b.iter().rev().take_while(|x| **x == 0).count();
        b[..16 - n].to_vec()
    }

    #[test]
    fn addr() {
        let b = encode_v4(Ipv4Addr::new(203, 0, 113, 75), 21118, 123_456_789);
        assert_eq!(decode_socket_addr(&b), Some("203.0.113.75:21118".parse().unwrap()));
    }

    #[test]
    fn bits() {
        assert_eq!(online_bits(&[0b1010_0000], 3), vec![true, false, true]);
    }

    #[test]
    fn roundtrip_kind() {
        let m = Outgoing::OnlineRequest { id: "x".into(), peers: vec!["a".into()] }.encode();
        assert_eq!(m[0] >> 3, tag::ONLINE_REQUEST as u8);
    }
}
