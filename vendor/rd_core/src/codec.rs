//! RustDesk's TCP framing: a 1-4 byte little-endian header holding
//! `(length << 2) | (header bytes - 1)`, then the payload. Once a session key is
//! set, every payload is sealed with XSalsa20-Poly1305 using a per-direction
//! counter (starting at 1) as the nonce.

use crate::config::ServerAddr;
use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::XSalsa20Poly1305;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const MAX_FRAME: usize = 0x3FFF_FFFF;

pub fn frame_header(n: usize) -> io::Result<Vec<u8>> {
    let h = if n <= 0x3F {
        vec![(n << 2) as u8]
    } else if n <= 0x3FFF {
        (((n << 2) | 1) as u16).to_le_bytes().to_vec()
    } else if n <= 0x3F_FFFF {
        (((n << 2) | 2) as u32).to_le_bytes()[..3].to_vec()
    } else if n <= MAX_FRAME {
        (((n << 2) | 3) as u32).to_le_bytes().to_vec()
    } else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame too big"));
    };
    Ok(h)
}

fn nonce(seq: u64) -> [u8; 24] {
    let mut n = [0u8; 24];
    n[..8].copy_from_slice(&seq.to_le_bytes());
    n
}

fn cipher(key: &[u8; 32]) -> XSalsa20Poly1305 {
    XSalsa20Poly1305::new(crypto_secretbox::Key::from_slice(key))
}

pub fn is_timeout(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
}

/// One direction's encryption state.
#[derive(Clone, Default)]
struct Seal {
    key: Option<[u8; 32]>,
    seq: u64,
}

fn write_frame(stream: &mut TcpStream, seal: &mut Seal, payload: &[u8]) -> io::Result<()> {
    let data = match &seal.key {
        Some(k) => {
            seal.seq += 1;
            cipher(k)
                .encrypt(crypto_secretbox::Nonce::from_slice(&nonce(seal.seq)), payload)
                .map_err(|_| io::Error::other("encrypt"))?
        }
        None => payload.to_vec(),
    };
    let mut out = frame_header(data.len())?;
    out.extend_from_slice(&data);
    stream.write_all(&out)
}

fn read_frame(stream: &mut TcpStream, seal: &mut Seal, timeout: Option<Duration>) -> io::Result<Vec<u8>> {
    stream.set_read_timeout(timeout)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head[..1])?;
    let head_len = (head[0] & 3) as usize + 1;
    stream.read_exact(&mut head[1..head_len])?;
    let n = (u32::from_le_bytes(head) >> 2) as usize;
    let mut data = vec![0u8; n];
    stream.read_exact(&mut data)?;
    if let Some(k) = &seal.key {
        if data.len() > 1 {
            seal.seq += 1;
            data = cipher(k)
                .decrypt(crypto_secretbox::Nonce::from_slice(&nonce(seal.seq)), data.as_slice())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "decrypt"))?;
        }
    }
    Ok(data)
}

pub struct FramedStream {
    stream: TcpStream,
    tx: Seal,
    rx: Seal,
}

impl FramedStream {
    pub fn connect(addr: &ServerAddr, timeout: Duration) -> io::Result<Self> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "keine Adresse");
        for sa in (addr.host.as_str(), addr.port).to_socket_addrs()? {
            // Its port may be taken up again for a direct connection to a peer
            // (rendezvous::dial_direct), as RustDesk does: hence reusable.
            let opened = (|| {
                let s = socket2::Socket::new(socket2::Domain::for_address(sa), socket2::Type::STREAM, None)?;
                s.set_reuse_address(true)?;
                #[cfg(unix)]
                s.set_reuse_port(true)?;
                s.connect_timeout(&sa.into(), timeout)?;
                Ok::<TcpStream, io::Error>(s.into())
            })();
            match opened {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    stream.set_write_timeout(Some(timeout))?;
                    return Ok(Self { stream, tx: Seal::default(), rx: Seal::default() });
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// A connection opened elsewhere (a direct one to the peer).
    pub fn from_tcp(stream: TcpStream, timeout: Duration) -> io::Result<Self> {
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(Self { stream, tx: Seal::default(), rx: Seal::default() })
    }

    pub fn local_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.stream.local_addr()
    }

    pub fn set_key(&mut self, key: &[u8; 32]) {
        self.tx = Seal { key: Some(*key), seq: 0 };
        self.rx = Seal { key: Some(*key), seq: 0 };
    }

    pub fn is_secured(&self) -> bool {
        self.tx.key.is_some()
    }

    pub fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        write_frame(&mut self.stream, &mut self.tx, payload)
    }

    pub fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        read_frame(&mut self.stream, &mut self.rx, Some(timeout))
    }

    /// Separate reading and writing halves (for a session that sends input
    /// while it receives video).
    pub fn split(self) -> io::Result<(FrameReader, FrameWriter)> {
        let w = self.stream.try_clone()?;
        Ok((FrameReader { stream: self.stream, seal: self.rx }, FrameWriter { stream: w, seal: self.tx }))
    }

    /// The raw socket, for a host program that continues the session itself.
    pub fn into_inner(self) -> TcpStream {
        self.stream
    }
}

pub struct FrameReader {
    stream: TcpStream,
    seal: Seal,
}

impl FrameReader {
    pub fn recv(&mut self, timeout: Option<Duration>) -> io::Result<Vec<u8>> {
        read_frame(&mut self.stream, &mut self.seal, timeout)
    }
}

pub struct FrameWriter {
    stream: TcpStream,
    seal: Seal,
}

impl FrameWriter {
    pub fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        write_frame(&mut self.stream, &mut self.seal, payload)
    }

    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headers() {
        assert_eq!(frame_header(5).unwrap(), vec![20]);
        assert_eq!(frame_header(100).unwrap(), (((100u16) << 2) | 1).to_le_bytes().to_vec());
        assert_eq!(frame_header(0x10000).unwrap().len(), 3);
        assert_eq!(frame_header(0x400000).unwrap().len(), 4);
    }
}
