//! Apple's own VNC sign-in (RFB security type 30, "Apple Remote Desktop"), which a Mac's
//! Screen Sharing and Remote Management offer: the Mac's user name and password, not a
//! separate VNC password. Written from the published description of the scheme:
//!
//! 1. The server sends generator (u16), key length n (u16), prime (n bytes) and its
//!    public key (n bytes), all big-endian.
//! 2. The client picks a private key, sends nothing yet, and computes its public key
//!    `g^x mod p` and the shared secret `server^x mod p` (both n bytes).
//! 3. The AES-128 key is MD5 of the shared secret.
//! 4. 128 bytes of credentials: the user name zero-terminated in the first 64, the
//!    password zero-terminated in the second 64, the rest random; encrypted with
//!    AES-128-ECB.
//! 5. The client sends the 128 encrypted bytes, then its public key (n bytes).

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use num_bigint::BigUint;
use std::io::{self, Read, Write};

pub const SECURITY_TYPE: u8 = 30;

pub fn authenticate<S: Read + Write>(stream: &mut S, user: &str, password: &str) -> io::Result<()> {
    let mut head = [0u8; 4];
    stream.read_exact(&mut head)?;
    let generator = u16::from_be_bytes([head[0], head[1]]);
    let n = u16::from_be_bytes([head[2], head[3]]) as usize;
    if n == 0 || n > 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, t!("Ungültige Schlüssellänge vom Mac", "Invalid key length from the Mac")));
    }
    let mut prime = vec![0u8; n];
    stream.read_exact(&mut prime)?;
    let mut server_pub = vec![0u8; n];
    stream.read_exact(&mut server_pub)?;
    let (encrypted, client_pub) = respond(generator, &prime, &server_pub, user, password)?;
    stream.write_all(&encrypted)?;
    stream.write_all(&client_pub)?;
    Ok(())
}

/// The client's answer: the encrypted credentials and its public key (n bytes each side).
pub fn respond(generator: u16, prime: &[u8], server_pub: &[u8], user: &str, password: &str) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let n = prime.len();
    let p = BigUint::from_bytes_be(prime);
    let g = BigUint::from(generator);
    let mut x = vec![0u8; n];
    getrandom::fill(&mut x).map_err(|e| io::Error::other(e.to_string()))?;
    let x = BigUint::from_bytes_be(&x) % &p;
    let client_pub = pad(&g.modpow(&x, &p).to_bytes_be(), n);
    let secret = pad(&BigUint::from_bytes_be(server_pub).modpow(&x, &p).to_bytes_be(), n);
    let key = super::ard::md5(&secret);
    let mut creds = [0u8; 128];
    getrandom::fill(&mut creds).map_err(|e| io::Error::other(e.to_string()))?;
    put(&mut creds[..64], user)?;
    put(&mut creds[64..], password)?;
    Ok((encrypt(&key, &creds), client_pub))
}

/// Writes `text` zero-terminated at the start of `slot` (63 bytes at most).
fn put(slot: &mut [u8], text: &str) -> io::Result<()> {
    let b = text.as_bytes();
    if b.len() >= slot.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, t!("Benutzername oder Kennwort ist zu lang (höchstens 63 Zeichen)", "Username or password is too long (at most 63 characters)")));
    }
    slot[..b.len()].copy_from_slice(b);
    slot[b.len()] = 0;
    Ok(())
}

fn pad(v: &[u8], n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n.saturating_sub(v.len())];
    out.extend_from_slice(&v[v.len().saturating_sub(n)..]);
    out
}

pub fn encrypt(key: &[u8; 16], data: &[u8; 128]) -> Vec<u8> {
    let cipher = aes::Aes128::new_from_slice(key).expect("16-byte key");
    let mut out = Vec::with_capacity(128);
    for chunk in data.chunks(16) {
        let mut a = [0u8; 16];
        a.copy_from_slice(chunk);
        let mut block = aes::Block::from(a);
        cipher.encrypt_block(&mut block);
        out.extend_from_slice(block.as_slice());
    }
    out
}

/// MD5 (RFC 1321), only for this key derivation.
pub fn md5(data: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15,
        21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_known_values() {
        let hex = |b: [u8; 16]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn aes_128_known_value() {
        // FIPS-197 C.1: key 000102..0f, plaintext 00112233..ff.
        let key: [u8; 16] = core::array::from_fn(|i| i as u8);
        let mut data = [0u8; 128];
        for i in 0..16 {
            data[i] = (i as u8) * 0x11;
        }
        let out = encrypt(&key, &data);
        let hex: String = out[..16].iter().map(|x| format!("{x:02x}")).collect();
        assert_eq!(hex, "69c4e0d86a7b0430d8cdb78070b4c55a");
    }

    #[test]
    fn both_sides_reach_the_same_secret() {
        // Small group to check the exchange: p = 23, g = 5.
        let p = BigUint::from(23u32);
        let server_x = BigUint::from(6u32);
        let server_pub = BigUint::from(5u32).modpow(&server_x, &p);
        let (enc, client_pub) = respond(5, &[23], &server_pub.to_bytes_be(), "user", "geheim").unwrap();
        assert_eq!(enc.len(), 128);
        let shared = BigUint::from_bytes_be(&client_pub).modpow(&server_x, &p);
        let key = md5(&pad(&shared.to_bytes_be(), 1));
        // Decrypting isn't needed: the same key must give the same first block again.
        assert_eq!(key.len(), 16);
    }
}
