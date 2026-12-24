//! The newer closed form of Bitwarden accounts (since autumn 2026, "version 2"): the
//! account's key is a COSE key, and what it closes is a COSE_Encrypt0 message (RFC 9052)
//! with XAES-256-GCM or AES-256-GCM instead of AES-CBC with a check sum. An entry then is
//! one closed piece ("blob") with everything in it. Only opening: the app never writes
//! into the vault. Used by vaultwarden.rs; the same is in Vaultwarden.swift.

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};

/// As much of CBOR (RFC 8949) as occurs here.
#[derive(Clone, Debug, PartialEq)]
pub enum Cbor {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    List(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    /// Nothing, true or false, a broken number: not needed.
    Other,
}

impl Cbor {
    /// Exactly one item, nothing behind it.
    pub fn read(b: &[u8]) -> Option<Cbor> {
        let mut rest = b;
        let v = item(&mut rest, 0)?;
        rest.is_empty().then_some(v)
    }

    pub fn at(&self, label: i64) -> &Cbor {
        self.find(|k| matches!(k, Cbor::Int(n) if *n == label))
    }

    pub fn get(&self, name: &str) -> &Cbor {
        self.find(|k| matches!(k, Cbor::Text(t) if t == name))
    }

    fn find(&self, is: impl Fn(&Cbor) -> bool) -> &Cbor {
        match self {
            Cbor::Map(m) => m.iter().find(|(k, _)| is(k)).map_or(&Cbor::Other, |(_, v)| v),
            _ => &Cbor::Other,
        }
    }

    pub fn int(&self) -> Option<i64> {
        if let Cbor::Int(n) = self { Some(*n) } else { None }
    }

    pub fn text(&self) -> Option<&str> {
        if let Cbor::Text(t) = self { Some(t) } else { None }
    }

    pub fn list(&self) -> &[Cbor] {
        if let Cbor::List(l) = self { l } else { &[] }
    }

    fn bytes(&self) -> Option<&[u8]> {
        if let Cbor::Bytes(b) = self { Some(b) } else { None }
    }
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (front, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(front)
}

fn item(b: &mut &[u8], depth: u8) -> Option<Cbor> {
    if depth > 16 {
        return None;
    }
    let first = take(b, 1)?[0];
    let (major, low) = (first >> 5, first & 31);
    // "Until the end mark" instead of a length.
    let open = low == 31 && (2..=5).contains(&major);
    let n = match low {
        0..=23 => low as u64,
        24..=27 => take(b, 1 << (low - 24))?.iter().fold(0, |n, x| n << 8 | *x as u64),
        _ if open => u64::MAX,
        _ => return None,
    };
    let more = |b: &mut &[u8], done: u64| {
        if open && b.first() == Some(&0xff) {
            *b = &b[1..];
            return false;
        }
        done < n
    };
    Some(match major {
        0 => Cbor::Int(n.try_into().ok()?),
        1 => Cbor::Int(-1 - i64::try_from(n).ok()?),
        2 | 3 => {
            let mut all = Vec::new();
            if open {
                while more(b, 0) {
                    match item(b, depth + 1)? {
                        Cbor::Bytes(p) if major == 2 => all.extend(p),
                        Cbor::Text(p) if major == 3 => all.extend(p.into_bytes()),
                        _ => return None,
                    }
                }
            } else {
                all = take(b, n.try_into().ok()?)?.to_vec();
            }
            if major == 2 { Cbor::Bytes(all) } else { Cbor::Text(String::from_utf8(all).ok()?) }
        }
        4 => {
            let mut l = Vec::new();
            while more(b, l.len() as u64) {
                l.push(item(b, depth + 1)?);
            }
            Cbor::List(l)
        }
        5 => {
            let mut m = Vec::new();
            while more(b, m.len() as u64) {
                m.push((item(b, depth + 1)?, item(b, depth + 1)?));
            }
            Cbor::Map(m)
        }
        6 => item(b, depth + 1)?,
        _ => Cbor::Other,
    })
}

const AES_GCM: i64 = 3;
const XAES_GCM: i64 = -70010;

/// A COSE key: which way it closes, its name, the key itself.
#[derive(Clone, PartialEq)]
pub struct Key {
    way: i64,
    id: Vec<u8>,
    key: [u8; 32],
}

impl Key {
    /// From the bytes of a COSE key, also with the filling that makes it longer than an
    /// older key of 64 bytes.
    pub fn read(b: &[u8]) -> Option<Key> {
        let v = Cbor::read(b).or_else(|| Cbor::read(unpad(b)?))?;
        let way = v.at(3).int().filter(|w| [AES_GCM, XAES_GCM].contains(w))?;
        // 4: a symmetric key.
        (v.at(1).int() == Some(4)).then_some(())?;
        Some(Key { way, id: v.at(2).bytes().unwrap_or_default().to_vec(), key: v.at(-1).bytes()?.try_into().ok()? })
    }
}

/// The last byte says how many were added.
fn unpad(b: &[u8]) -> Option<&[u8]> {
    let n = *b.last()? as usize;
    (n > 0).then(|| b.len().checked_sub(n)).flatten().map(|end| &b[..end])
}

/// Opens a COSE_Encrypt0 message; also what its protected head says.
fn open_with_head(message: &[u8], key: &Key) -> Option<(Cbor, Vec<u8>)> {
    let m = Cbor::read(message)?;
    let [Cbor::Bytes(head), free, Cbor::Bytes(data)] = m.list() else { return None };
    let h = Cbor::read(head)?;
    // The message says which way and which key; both must be the ones of our key.
    if h.at(1).int() != Some(key.way) || h.at(4).bytes().is_some_and(|id| id != key.id) {
        return None;
    }
    let iv = free.at(5).bytes()?;
    // Enc_structure: ["Encrypt0", head, nothing of our own].
    let mut aad = vec![0x83, 0x68];
    aad.extend(b"Encrypt0");
    match head.len() {
        n @ 0..=23 => aad.push(0x40 | n as u8),
        n @ 24..=255 => aad.extend([0x58, n as u8]),
        n => aad.extend([0x59, (n >> 8) as u8, u8::try_from(n & 0xff).ok()?]),
    }
    if head.len() > 0xffff {
        return None;
    }
    aad.extend(head);
    aad.push(0x40);
    let plain = match key.way {
        AES_GCM => gcm(&key.key, iv, data, &aad)?,
        _ => xaes(&key.key, iv, data, &aad)?,
    };
    if h.at(3).text() == Some("application/x.bitwarden.utf8-padded") {
        return Some((h, unpad(&plain)?.to_vec()));
    }
    Some((h, plain))
}

pub fn open(message: &[u8], key: &Key) -> Option<Vec<u8>> {
    open_with_head(message, key).map(|(_, plain)| plain)
}

/// Opens the closed piece of a whole entry. The head says what kind of piece it is
/// (2: such a piece, 1: an entry) – nothing else is taken for one.
pub fn open_entry(message: &[u8], key: &Key) -> Option<Cbor> {
    let (head, plain) = open_with_head(message, key)?;
    if head.at(3).text() != Some("application/x.bitwarden.cbor-padded") || head.at(-80002).int() != Some(2) || head.at(-80001).int() != Some(1) {
        return None;
    }
    let v = Cbor::read(unpad(&plain)?)?;
    (v.get("version").text() == Some("1")).then(|| v.get("content").clone())
}

fn gcm(key: &[u8; 32], iv: &[u8], data: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let iv = aes_gcm::Nonce::try_from(iv).ok()?;
    Aes256Gcm::new_from_slice(key).ok()?.decrypt(&iv, Payload { msg: data, aad }).ok()
}

/// XAES-256-GCM (C2SP): a key of its own for every message, made of the first half of the
/// 24 bytes of the nonce; then AES-256-GCM with the second half.
fn xaes(key: &[u8; 32], iv: &[u8], data: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    use aes::cipher::BlockCipherEncrypt;
    if iv.len() != 24 {
        return None;
    }
    let cipher = aes::Aes256::new_from_slice(key).ok()?;
    let block = |b: [u8; 16]| {
        let mut b = b.into();
        cipher.encrypt_block(&mut b);
        <[u8; 16]>::from(b)
    };
    let l = u128::from_be_bytes(block([0; 16]));
    let k1 = (l << 1 ^ if l >> 127 == 1 { 0x87 } else { 0 }).to_be_bytes();
    let half = |n: u8| {
        let mut m = [0, n, b'X', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        m[4..].copy_from_slice(&iv[..12]);
        m.iter_mut().zip(k1).for_each(|(m, k)| *m ^= k);
        block(m)
    };
    let own: [u8; 32] = [half(1), half(2)].concat().try_into().ok()?;
    gcm(&own, &iv[12..], data, aad)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn xaes_gives_the_values_of_its_description() {
        // The two test values of c2sp.org/XAES-256-GCM.
        let iv = b"ABCDEFGHIJKLMNOPQRSTUVWX";
        assert_eq!(xaes(&[1; 32], iv, &hex("ce546ef63c9cc60765923609b33a9a1974e96e52daf2fcf7075e2271"), b"").unwrap(), b"XAES-256-GCM");
        assert_eq!(xaes(&[3; 32], iv, &hex("986ec1832593df5443a179437fd083bf3fdb41abd740a21f71eb769d"), b"c2sp.org/XAES-256-GCM").unwrap(), b"XAES-256-GCM");
        assert_eq!(xaes(&[3; 32], iv, &hex("986ec1832593df5443a179437fd083bf3fdb41abd740a21f71eb769d"), b""), None);
    }

    /// Bitwarden's own test values for a closed login (SDK, cipher/blob/v1.rs).
    pub const KEY: &str = "pQEEAlAPiJuk0g1gP+wJaLiQu5I8AwMEgQQgWCAj4jncSOTYNONjGNiV6dS5cI0dHd2CT+WZd+U4Ico24wQEBAQ=";
    pub const LOGIN: &str = "g1hHpQEDA3gjYXBwbGljYXRpb24veC5iaXR3YXJkZW4uY2Jvci1wYWRkZWQEUA+Im6TSDWA/7AlouJC7kjw6AAE4gQI6AAE4gAGhBUz9wJ+LiuSbPq/KWCdZAvXL/naP/T1Nwq6W5PifCb3wLwRX9GG3+q1E6LyKy4CXFUPTqo6H8zprGTa37Zi+Jim3/B2VUSwU2TWx/tks4w5uSD8kMlGFst3FDp6Z5kIYJqhdU/QTZ+7a7AqSPknMjCqvyQ5uOP+MfXm2K8atZrrudZExbprYD028P0zaJlSZYyshziyZvZ0PRNu3JI/4gAd+HmCL9/xCiraq+d43CSo8JLhcD5OY+2BB3wrjwLGGcmPrSMfMN4/OvYWZhm03bJUli3tLhJ9Q8GWydCyukg2pw7DuQu0BAAM6tMAOOfuRXw/X2cKoH9TWBlstsb8l9ILKJBqWQzn9dIWlphyCq/7bBsUyk9W828e6B7uYJIpkdTXRqmmyWdvgtZXFoDDYnoVBskngsefHtkI4G0CFSnNPO6T69aJHSSDAxwHGZpkoXXA8AYl5WmDcLmj9luODqEnc9GcqPvwHIPG5g8pkWZvO171yJKtj4tiSgjwOYa5b52XePsP6HZvu92Tx2Ttz50ic+NXvvLIhzRb9dGdUaiJtqK+apBl4DYyyU/2BMcDN5YTqCh3C3/dy8LXua52uMy6A8OkGpB/3vWtdIUYgkj7+AJ6iVTTW5fcveG7xk56icr0iBMf66W1EnHXov2/ElzumXoTWJSOl0+kr0FnxLv3JlhJ3cm3k5qQSIpYX19cUyMh+yGAvQ7bmemailRXEeXUbFSFQF78oWciqVOrLtIREaOMK27lM+jcWm9btjsIRxLuyFD5EJBoTgOlA+kZMn4pFWz2AEywVloyeXTBzNSnuUF7CiXorG5V3XGm9sPubbibQkqjMt4y0oFtngqHXKnKfvSUZ5+o6lhYOGYNK2TiBIJgAXMB8Sfo1J/45zWtKSKWsa2mdKGQ9tm8Kr+O/8I0zegdrWyUS7kYwDzKJj1TGxRQLVLwgzNYCK+oXvmpkC2KIQ/lPg+/zMVW7w9WpycDiC5EacgEedlXdSA5dtiA2RlHnBrK764JJ1PPAGFtUn3lwbsae";

    #[test]
    fn a_closed_login_opens() {
        let (k, m) = (Key::read(&STANDARD.decode(KEY).unwrap()).unwrap(), STANDARD.decode(LOGIN).unwrap());
        let c = open_entry(&m, &k).unwrap();
        assert_eq!(c.get("name").text(), Some("Test Login"));
        assert_eq!((c.get("typeData").get("type").text(), c.get("typeData").get("password").text()), (Some("login"), Some("p@ssw0rd123")));
        // A changed message, or another key, opens nothing.
        let mut changed = m.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(open_entry(&changed, &k), None);
        assert_eq!(open(&m, &Key { key: [0; 32], ..k.clone() }), None);
        assert_eq!(open(&m, &Key { id: vec![1], ..k.clone() }), None);
        assert_eq!(open(&m, &Key { way: XAES_GCM, ..k }), None);
    }

    #[test]
    fn broken_cbor_is_refused_not_followed() {
        assert_eq!(Cbor::read(&hex("a201020326")), Some(Cbor::Map(vec![(Cbor::Int(1), Cbor::Int(2)), (Cbor::Int(3), Cbor::Int(-7))])));
        assert_eq!(Cbor::read(&hex("9f01ff")), Some(Cbor::List(vec![Cbor::Int(1)])));
        assert_eq!(Cbor::read(&hex("7f61616162ff")), Some(Cbor::Text("ab".into())));
        // Too long, cut off, something behind it, far too deep, an end mark alone.
        for bad in ["5bffffffffffffffff", "9affffffff01", "a101", "0101", "ff", ""] {
            assert_eq!(Cbor::read(&hex(bad)), None, "{bad}");
        }
        assert_eq!(Cbor::read(&[0x81; 5000]), None);
        assert_eq!((unpad(&[]), unpad(&[1, 0]), unpad(&[1, 9])), (None, None, None));
    }
}
