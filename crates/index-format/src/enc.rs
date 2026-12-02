//! Canonical binary primitives: shortest-form LEB128 varints, length-prefixed
//! UTF-8 strings, fixed arrays. Decoders check every length against the bytes
//! remaining before allocating.

use crate::error::{Error, Result};

pub(crate) fn put_v(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

pub(crate) fn put_str(out: &mut Vec<u8>, s: &str) {
    put_v(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// A byte reader over a bounded range.
pub(crate) trait Read {
    fn u8(&mut self) -> Result<u8>;
    fn remaining(&self) -> u64;
    fn read_into(&mut self, buf: &mut [u8]) -> Result<()>;
    fn skip(&mut self, n: u64) -> Result<()>;

    /// Shortest-form unsigned LEB128, at most 64 bits.
    fn v(&mut self) -> Result<u64> {
        let mut x: u64 = 0;
        for i in 0..10u32 {
            let b = self.u8()?;
            if i == 9 && b > 1 {
                return Err(Error::Decode("varint overflows 64 bits"));
            }
            x |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    return Err(Error::Decode("overlong varint"));
                }
                return Ok(x);
            }
        }
        Err(Error::Decode("varint overflows 64 bits"))
    }

    fn v_u32(&mut self) -> Result<u32> {
        u32::try_from(self.v()?).map_err(|_| Error::Decode("value exceeds u32"))
    }

    fn bytes(&mut self, n: u64) -> Result<Vec<u8>> {
        if n > self.remaining() {
            return Err(Error::Decode("length exceeds input"));
        }
        let mut b = vec![0u8; n as usize];
        self.read_into(&mut b)?;
        Ok(b)
    }

    fn str(&mut self) -> Result<String> {
        let n = self.v()?;
        String::from_utf8(self.bytes(n)?).map_err(|_| Error::Decode("invalid UTF-8"))
    }

    fn arr<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut a = [0u8; N];
        self.read_into(&mut a)?;
        Ok(a)
    }

    fn u32le(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.arr::<4>()?))
    }
}

pub(crate) struct Slice<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Slice<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Self {
        Slice { b, pos: 0 }
    }
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }
    pub(crate) fn done(&self) -> Result<()> {
        if self.pos == self.b.len() {
            Ok(())
        } else {
            Err(Error::Decode("trailing bytes"))
        }
    }
}

impl Read for Slice<'_> {
    fn u8(&mut self) -> Result<u8> {
        let b = *self.b.get(self.pos).ok_or(Error::Decode("unexpected end of input"))?;
        self.pos += 1;
        Ok(b)
    }
    fn remaining(&self) -> u64 {
        (self.b.len() - self.pos) as u64
    }
    fn read_into(&mut self, buf: &mut [u8]) -> Result<()> {
        let end = self.pos.checked_add(buf.len()).filter(|&e| e <= self.b.len());
        let end = end.ok_or(Error::Decode("unexpected end of input"))?;
        buf.copy_from_slice(&self.b[self.pos..end]);
        self.pos = end;
        Ok(())
    }
    fn skip(&mut self, n: u64) -> Result<()> {
        if n > self.remaining() {
            return Err(Error::Decode("unexpected end of input"));
        }
        self.pos += n as usize;
        Ok(())
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_round_trip_and_canonical() {
        for v in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX] {
            let mut b = Vec::new();
            put_v(&mut b, v);
            let mut r = Slice::new(&b);
            assert_eq!(r.v().unwrap(), v);
            r.done().unwrap();
        }
        // 0 encoded in two bytes is overlong.
        assert_eq!(Slice::new(&[0x80, 0x00]).v(), Err(Error::Decode("overlong varint")));
        // 1 encoded in two bytes is overlong.
        assert_eq!(Slice::new(&[0x81, 0x00]).v(), Err(Error::Decode("overlong varint")));
        // 2^64 overflows.
        let over = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        assert!(Slice::new(&over).v().is_err());
        assert!(Slice::new(&[0x80; 11]).v().is_err());
    }
}
