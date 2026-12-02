//! Wire format v1 (design.md "Wire format v1"). Pure encode/decode; no state.

use crate::Digest;

pub const MAGIC: &[u8; 4] = b"IXMS";
pub const VERSION: u8 = 1;
/// Smallest and largest message any side may accept.
pub const MIN_RECV: usize = 16 * 1024;
pub const MAX_RECV: usize = 1024 * 1024;
/// Bytes reserved for the header of a Data / ManifestData message.
pub const DATA_OVERHEAD: usize = 32;
/// Largest segment (in chunks) whose bitmap snapshot fits `MIN_RECV`:
/// `1 + 32 + 3 (nchunks varint) + 1 + ceil(n/8) <= 16384` (DECISION 6).
pub const MAX_SEGMENT_CHUNKS: usize = 130_776;

pub const T_HELLO: u8 = 0x01;
pub const T_ADVERTISE: u8 = 0x02;
pub const T_SNAPSHOT: u8 = 0x03;
pub const T_DELTA: u8 = 0x04;
pub const T_HAVE_REQUEST: u8 = 0x05;
pub const T_REQUEST: u8 = 0x06;
pub const T_CANCEL: u8 = 0x07;
pub const T_DATA: u8 = 0x08;
pub const T_REJECT: u8 = 0x09;
pub const T_MANIFEST_REQUEST: u8 = 0x0A;
pub const T_MANIFEST_DATA: u8 = 0x0B;
pub const EXTENSION_MIN: u8 = 0x40;

/// Reject reasons.
pub const R_NOT_HELD: u8 = 1;
pub const R_BUSY: u8 = 2;
pub const R_UNKNOWN_CHUNK: u8 = 3;
pub const R_MANIFEST_NOT_HELD: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Snapshot {
    /// Whole bitmap: bit i is bit (i mod 8), LSB first, of byte i/8.
    Bitmap(Vec<u8>),
    /// Whole snapshot as ascending chunk indices.
    List(Vec<u64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Hello {
        version: u8,
        max_recv: u64,
        nonce: [u8; 8],
        manifest: Option<([u8; 32], u64)>,
    },
    Advertise {
        id: [u8; 32],
        sequence: u64,
    },
    HaveSnapshot {
        digest: Digest,
        nchunks: u64,
        body: Snapshot,
    },
    HaveDelta {
        digest: Digest,
        set: Vec<u64>,
        clear: Vec<u64>,
    },
    HaveRequest {
        digest: Digest,
    },
    Request {
        req: u64,
        root: [u8; 32],
    },
    Cancel {
        req: u64,
    },
    Data {
        req: u64,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
    },
    Reject {
        req: u64,
        reason: u8,
    },
    ManifestRequest {
        req: u64,
        id: [u8; 32],
    },
    ManifestData {
        req: u64,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
    },
    /// Type 0x40..=0xff: ignored.
    Extension(u8),
}

/// Decode failure: always a protocol error for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

pub fn put_v(out: &mut Vec<u8>, mut v: u64) {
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

pub fn v_len(v: u64) -> usize {
    let bits = 64 - v.leading_zeros() as usize;
    bits.div_ceil(7).max(1)
}

fn put_list(out: &mut Vec<u8>, ix: &[u64]) {
    put_v(out, ix.len() as u64);
    let mut prev = 0;
    for (i, &x) in ix.iter().enumerate() {
        put_v(out, if i == 0 { x } else { x - prev });
        prev = x;
    }
}

/// Encoded size of an index list.
pub fn list_len(ix: &[u64]) -> usize {
    let mut n = v_len(ix.len() as u64);
    let mut prev = 0;
    for (i, &x) in ix.iter().enumerate() {
        n += v_len(if i == 0 { x } else { x - prev });
        prev = x;
    }
    n
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        match self {
            Msg::Hello {
                version,
                max_recv,
                nonce,
                manifest,
            } => {
                o.push(T_HELLO);
                o.extend_from_slice(MAGIC);
                o.push(*version);
                put_v(&mut o, *max_recv);
                o.extend_from_slice(nonce);
                o.push(manifest.is_some() as u8);
                if let Some((id, seq)) = manifest {
                    o.extend_from_slice(id);
                    put_v(&mut o, *seq);
                }
            }
            Msg::Advertise { id, sequence } => {
                o.push(T_ADVERTISE);
                o.extend_from_slice(id);
                put_v(&mut o, *sequence);
            }
            Msg::HaveSnapshot {
                digest,
                nchunks,
                body,
            } => {
                o.push(T_SNAPSHOT);
                o.extend_from_slice(digest);
                put_v(&mut o, *nchunks);
                match body {
                    Snapshot::Bitmap(bits) => {
                        o.push(0);
                        o.extend_from_slice(bits);
                    }
                    Snapshot::List(ix) => {
                        o.push(1);
                        put_list(&mut o, ix);
                    }
                }
            }
            Msg::HaveDelta { digest, set, clear } => {
                o.push(T_DELTA);
                o.extend_from_slice(digest);
                put_list(&mut o, set);
                put_list(&mut o, clear);
            }
            Msg::HaveRequest { digest } => {
                o.push(T_HAVE_REQUEST);
                o.extend_from_slice(digest);
            }
            Msg::Request { req, root } => {
                o.push(T_REQUEST);
                put_v(&mut o, *req);
                o.extend_from_slice(root);
            }
            Msg::Cancel { req } => {
                o.push(T_CANCEL);
                put_v(&mut o, *req);
            }
            Msg::Data {
                req,
                offset,
                total,
                bytes,
            }
            | Msg::ManifestData {
                req,
                offset,
                total,
                bytes,
            } => {
                o.push(if matches!(self, Msg::Data { .. }) {
                    T_DATA
                } else {
                    T_MANIFEST_DATA
                });
                put_v(&mut o, *req);
                put_v(&mut o, *offset);
                put_v(&mut o, *total);
                o.extend_from_slice(bytes);
            }
            Msg::Reject { req, reason } => {
                o.push(T_REJECT);
                put_v(&mut o, *req);
                o.push(*reason);
            }
            Msg::ManifestRequest { req, id } => {
                o.push(T_MANIFEST_REQUEST);
                put_v(&mut o, *req);
                o.extend_from_slice(id);
            }
            Msg::Extension(t) => o.push(*t),
        }
        o
    }

    pub fn decode(b: &[u8]) -> Result<Msg, DecodeError> {
        let mut r = Rd { b, p: 0 };
        let t = r.u8()?;
        if t >= EXTENSION_MIN {
            return Ok(Msg::Extension(t));
        }
        let m = match t {
            T_HELLO => {
                if &r.arr::<4>()? != MAGIC {
                    return Err(DecodeError("bad magic"));
                }
                let version = r.u8()?;
                let max_recv = r.v()?;
                let nonce = r.arr::<8>()?;
                let flags = r.u8()?;
                if flags & !1 != 0 {
                    return Err(DecodeError("reserved Hello flag set"));
                }
                let manifest = if flags & 1 == 1 {
                    Some((r.arr::<32>()?, r.v()?))
                } else {
                    None
                };
                Msg::Hello {
                    version,
                    max_recv,
                    nonce,
                    manifest,
                }
            }
            T_ADVERTISE => Msg::Advertise {
                id: r.arr()?,
                sequence: r.v()?,
            },
            T_SNAPSHOT => {
                let digest = r.arr()?;
                let nchunks = r.v()?;
                let body = match r.u8()? {
                    0 => Snapshot::Bitmap(r.rest().to_vec()),
                    1 => Snapshot::List(r.list()?),
                    _ => return Err(DecodeError("unknown snapshot encoding")),
                };
                Msg::HaveSnapshot {
                    digest,
                    nchunks,
                    body,
                }
            }
            T_DELTA => {
                let digest = r.arr()?;
                let set = r.list()?;
                let clear = r.list()?;
                if set.is_empty() && clear.is_empty() {
                    return Err(DecodeError("empty delta"));
                }
                Msg::HaveDelta { digest, set, clear }
            }
            T_HAVE_REQUEST => Msg::HaveRequest { digest: r.arr()? },
            T_REQUEST => Msg::Request {
                req: r.v()?,
                root: r.arr()?,
            },
            T_CANCEL => Msg::Cancel { req: r.v()? },
            T_DATA | T_MANIFEST_DATA => {
                let (req, offset, total) = (r.v()?, r.v()?, r.v()?);
                let bytes = r.rest().to_vec();
                if bytes.is_empty() {
                    return Err(DecodeError("empty fragment"));
                }
                if t == T_DATA {
                    Msg::Data {
                        req,
                        offset,
                        total,
                        bytes,
                    }
                } else {
                    Msg::ManifestData {
                        req,
                        offset,
                        total,
                        bytes,
                    }
                }
            }
            T_REJECT => {
                let req = r.v()?;
                let reason = r.u8()?;
                if !(1..=4).contains(&reason) {
                    return Err(DecodeError("unknown reject reason"));
                }
                Msg::Reject { req, reason }
            }
            T_MANIFEST_REQUEST => Msg::ManifestRequest {
                req: r.v()?,
                id: r.arr()?,
            },
            _ => return Err(DecodeError("unknown message type")),
        };
        if r.p != b.len() {
            return Err(DecodeError("trailing bytes"));
        }
        Ok(m)
    }
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl Rd<'_> {
    fn u8(&mut self) -> Result<u8, DecodeError> {
        let x = *self.b.get(self.p).ok_or(DecodeError("truncated"))?;
        self.p += 1;
        Ok(x)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let s = self
            .b
            .get(self.p..self.p + N)
            .ok_or(DecodeError("truncated"))?;
        self.p += N;
        Ok(s.try_into().unwrap())
    }
    fn rest(&mut self) -> &[u8] {
        let s = &self.b[self.p..];
        self.p = self.b.len();
        s
    }
    /// Unsigned LEB128, shortest form, at most 64 bits.
    fn v(&mut self) -> Result<u64, DecodeError> {
        let mut x: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            let part = (b & 0x7f) as u64;
            if i == 9 && part > 1 {
                return Err(DecodeError("varint overflow"));
            }
            x |= part << (7 * i);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    return Err(DecodeError("overlong varint"));
                }
                return Ok(x);
            }
        }
        Err(DecodeError("varint too long"))
    }
    /// Index list: strictly ascending; length bounded by the bytes left.
    fn list(&mut self) -> Result<Vec<u64>, DecodeError> {
        let n = self.v()?;
        if n > (self.b.len() - self.p) as u64 {
            return Err(DecodeError("list longer than message"));
        }
        let mut out = Vec::with_capacity(n as usize);
        let mut prev = 0u64;
        for i in 0..n {
            let d = self.v()?;
            let x = if i == 0 {
                d
            } else {
                if d == 0 {
                    return Err(DecodeError("index delta must be at least 1"));
                }
                prev.checked_add(d).ok_or(DecodeError("index overflow"))?
            };
            out.push(x);
            prev = x;
        }
        Ok(out)
    }
}
