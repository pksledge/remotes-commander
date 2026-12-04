//! Minimal protobuf reading and writing, enough for RustDesk's messages.

#[derive(Default, Clone, Debug)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    fn key(&mut self, field: u32, wire: u8) {
        self.varint(((field as u64) << 3) | wire as u64);
    }

    /// A varint field; zero is left out, as proto3 does.
    pub fn uint(&mut self, field: u32, v: u64) -> &mut Self {
        if v != 0 {
            self.key(field, 0);
            self.varint(v);
        }
        self
    }

    /// A varint field written even when zero (a oneof member, where zero is a choice).
    pub fn always_uint(&mut self, field: u32, v: u64) -> &mut Self {
        self.key(field, 0);
        self.varint(v);
        self
    }

    /// A zigzag-encoded signed field (sint32).
    pub fn sint(&mut self, field: u32, v: i32) -> &mut Self {
        self.uint(field, ((v << 1) ^ (v >> 31)) as u32 as u64)
    }

    /// A packed repeated varint field (repeated enums); empty is left out.
    pub fn packed(&mut self, field: u32, values: &[u64]) -> &mut Self {
        if !values.is_empty() {
            let mut inner = Writer::new();
            for v in values {
                inner.varint(*v);
            }
            self.always_bytes(field, &inner.buf);
        }
        self
    }

    pub fn bool(&mut self, field: u32, v: bool) -> &mut Self {
        self.uint(field, v as u64)
    }

    /// A bytes field; empty is left out.
    pub fn bytes(&mut self, field: u32, v: &[u8]) -> &mut Self {
        if !v.is_empty() {
            self.always_bytes(field, v);
        }
        self
    }

    pub fn string(&mut self, field: u32, v: &str) -> &mut Self {
        self.bytes(field, v.as_bytes())
    }

    /// A length-delimited field written even when empty (repeated items, sub-messages).
    pub fn always_bytes(&mut self, field: u32, v: &[u8]) -> &mut Self {
        self.key(field, 2);
        self.varint(v.len() as u64);
        self.buf.extend_from_slice(v);
        self
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed(u64),
}

#[derive(Debug, Clone)]
pub struct Fields<'a>(pub Vec<(u32, Value<'a>)>);

fn read_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut r = 0u64;
    let mut shift = 0;
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        if shift >= 64 {
            return None;
        }
        r |= ((c & 0x7f) as u64) << shift;
        shift += 7;
        if c < 0x80 {
            return Some(r);
        }
    }
}

pub fn parse(b: &[u8]) -> Option<Fields<'_>> {
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let k = read_varint(b, &mut i)?;
        let field = (k >> 3) as u32;
        let v = match k & 7 {
            0 => Value::Varint(read_varint(b, &mut i)?),
            1 => {
                let s = b.get(i..i + 8)?;
                i += 8;
                Value::Fixed(u64::from_le_bytes(s.try_into().ok()?))
            }
            2 => {
                let n = read_varint(b, &mut i)? as usize;
                let end = i.checked_add(n)?;
                let s = b.get(i..end)?;
                i = end;
                Value::Bytes(s)
            }
            5 => {
                let s = b.get(i..i + 4)?;
                i += 4;
                Value::Fixed(u32::from_le_bytes(s.try_into().ok()?) as u64)
            }
            _ => return None,
        };
        out.push((field, v));
    }
    Some(Fields(out))
}

impl<'a> Fields<'a> {
    pub fn bytes(&self, f: u32) -> Option<&'a [u8]> {
        self.0.iter().rev().find_map(|(n, v)| match v {
            Value::Bytes(b) if *n == f => Some(*b),
            _ => None,
        })
    }

    pub fn all_bytes(&self, f: u32) -> Vec<&'a [u8]> {
        self.0
            .iter()
            .filter_map(|(n, v)| match v {
                Value::Bytes(b) if *n == f => Some(*b),
                _ => None,
            })
            .collect()
    }

    pub fn vec(&self, f: u32) -> Vec<u8> {
        self.bytes(f).map(<[u8]>::to_vec).unwrap_or_default()
    }

    pub fn string(&self, f: u32) -> String {
        self.bytes(f).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
    }

    pub fn sint(&self, f: u32) -> i32 {
        let v = self.varint(f) as u32;
        ((v >> 1) as i32) ^ -((v & 1) as i32)
    }

    pub fn varint(&self, f: u32) -> u64 {
        self.0
            .iter()
            .rev()
            .find_map(|(n, v)| match v {
                Value::Varint(x) if *n == f => Some(*x),
                _ => None,
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let mut w = Writer::new();
        w.string(1, "abc").uint(2, 300).bool(8, true).always_bytes(3, b"");
        let f = parse(&w.buf).unwrap();
        assert_eq!(f.string(1), "abc");
        assert_eq!(f.varint(2), 300);
        assert_eq!(f.varint(8), 1);
        assert_eq!(f.bytes(3), Some(&b""[..]));
    }
}
