//! UltraVNC's sign-in with a Windows user name and password, "MS-Logon II"
//! (RFB security type 17), as libvncclient implements it (HandleMSLogonAuth):
//!
//! 1. The server sends three 64-bit numbers, big-endian: generator, modulus and its
//!    public value of a Diffie-Hellman exchange.
//! 2. The client picks a secret, sends its public value (generator^secret mod modulus)
//!    and derives the shared key (server value^secret mod modulus), 8 bytes big-endian.
//! 3. User name (256 bytes) and password (64 bytes), zero-terminated in random filler,
//!    are each encrypted with that key: DES in CBC mode, the key also serving as the
//!    first block's chaining value, with VNC's mirrored key bits (vncEncryptBytes2).
//! 4. The SecurityResult follows as usual.

use std::io::{self, Read, Write};

pub const SECURITY_TYPE: u8 = 17;

fn mul_mod(a: u64, b: u64, m: u64) -> u64 {
    ((a as u128 * b as u128) % m as u128) as u64
}

fn pow_mod(mut base: u64, mut exp: u64, m: u64) -> u64 {
    if m <= 1 {
        return 0;
    }
    let mut out = 1u64;
    base %= m;
    while exp > 0 {
        if exp & 1 == 1 {
            out = mul_mod(out, base, m);
        }
        base = mul_mod(base, base, m);
        exp >>= 1;
    }
    out
}

/// vncEncryptBytes2: DES-CBC over the whole buffer, the key doubling as the IV.
fn encrypt_cbc(buf: &mut [u8], key: [u8; 8]) {
    let des_key = super::des::vnc_key(&key);
    let mut prev = key;
    for chunk in buf.chunks_mut(8) {
        let mut block = [0u8; 8];
        for j in 0..8 {
            block[j] = chunk[j] ^ prev[j];
        }
        let out = super::des::encrypt_block(des_key, block);
        chunk.copy_from_slice(&out);
        prev = out;
    }
}

/// Random filler with the text and a closing zero at the front.
fn field(text: &str, len: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0u8; len];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    let t = text.as_bytes();
    let n = t.len().min(len - 1);
    b[..n].copy_from_slice(&t[..n]);
    b[n] = 0;
    Ok(b)
}

pub fn authenticate<S: Read + Write>(stream: &mut S, user: &str, password: &str) -> io::Result<()> {
    let mut nums = [0u8; 24];
    stream.read_exact(&mut nums)?;
    let num = |i: usize| u64::from_be_bytes(nums[i * 8..i * 8 + 8].try_into().unwrap());
    let (generator, modulus, server_pub) = (num(0), num(1), num(2));
    if modulus <= 1 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, t!("UltraVNC-Anmeldung: ungültige Schlüsselwerte vom Server", "UltraVNC login: invalid key values from the server")));
    }
    let mut secret = [0u8; 8];
    getrandom::fill(&mut secret).map_err(|e| io::Error::other(e.to_string()))?;
    let secret = u64::from_be_bytes(secret) % (modulus - 1) + 1;
    let our_pub = pow_mod(generator, secret, modulus);
    let key = pow_mod(server_pub, secret, modulus).to_be_bytes();

    let mut name = field(user, 256)?;
    let mut pass = field(password, 64)?;
    encrypt_cbc(&mut name, key);
    encrypt_cbc(&mut pass, key);
    let mut out = Vec::with_capacity(8 + 256 + 64);
    out.extend_from_slice(&our_pub.to_be_bytes());
    out.extend_from_slice(&name);
    out.extend_from_slice(&pass);
    stream.write_all(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_reach_the_same_key() {
        let (g, m) = (5u64, 0xFFFF_FFFF_FFFF_FFC5);
        let (a, b) = (0x1234_5678_9abc_def1u64, 0x0fed_cba9_8765_4321u64);
        let (pa, pb) = (pow_mod(g, a, m), pow_mod(g, b, m));
        assert_eq!(pow_mod(pb, a, m), pow_mod(pa, b, m));
    }

    #[test]
    fn cbc_chains_blocks() {
        // Two equal plain blocks must not give equal cipher blocks.
        let mut buf = [7u8; 16];
        encrypt_cbc(&mut buf, *b"schluss!");
        assert_ne!(buf[..8], buf[8..]);
    }
}
