//! Records, tombstones, their encoding, and the title tokenizer.

use std::collections::BTreeSet;

use crate::enc::{put_str, put_v, Read};
use crate::error::{Error, Result};

/// One Internet Archive item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub identifier: String,
    /// v1 BitTorrent infohash (IA `btih`).
    pub infohash: [u8; 20],
    pub title: String,
    /// Item size in bytes (IA `item_size`).
    pub size: u64,
    pub mediatype: String,
    pub collections: Vec<String>,
}

/// A segment entry: a live record, or a tombstone deleting an identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Live(Record),
    Tombstone(String),
}

impl Entry {
    pub fn identifier(&self) -> &str {
        match self {
            Entry::Live(r) => &r.identifier,
            Entry::Tombstone(id) => id,
        }
    }
    pub fn into_live(self) -> Option<Record> {
        match self {
            Entry::Live(r) => Some(r),
            Entry::Tombstone(_) => None,
        }
    }
}

impl From<Record> for Entry {
    fn from(r: Record) -> Self {
        Entry::Live(r)
    }
}

pub(crate) fn encode_entry(e: &Entry, out: &mut Vec<u8>) {
    match e {
        Entry::Tombstone(id) => {
            out.push(1);
            put_str(out, id);
        }
        Entry::Live(r) => {
            out.push(0);
            put_str(out, &r.identifier);
            out.extend_from_slice(&r.infohash);
            put_str(out, &r.title);
            put_v(out, r.size);
            put_str(out, &r.mediatype);
            put_v(out, r.collections.len() as u64);
            for c in &r.collections {
                put_str(out, c);
            }
        }
    }
}

pub(crate) fn decode_entry(r: &mut impl Read) -> Result<Entry> {
    let kind = r.u8()?;
    let identifier = r.str()?;
    if identifier.is_empty() {
        return Err(Error::Decode("empty identifier"));
    }
    match kind {
        1 => Ok(Entry::Tombstone(identifier)),
        0 => {
            let infohash = r.arr::<20>()?;
            let title = r.str()?;
            let size = r.v()?;
            let mediatype = r.str()?;
            let n = r.v()?;
            if n > r.remaining() {
                return Err(Error::Decode("collection count exceeds input"));
            }
            let mut collections = Vec::with_capacity(n as usize);
            for _ in 0..n {
                collections.push(r.str()?);
            }
            Ok(Entry::Live(Record { identifier, infohash, title, size, mediatype, collections }))
        }
        _ => Err(Error::Decode("unknown entry kind")),
    }
}

/// Longest token kept, in bytes; longer tokens are cut on a char boundary.
pub const MAX_TERM_BYTES: usize = 64;

/// The Unicode version whose tables the tokenizer uses (that of the pinned
/// toolchain's `core`). A change is a tokenizer change; see design.md.
pub const TOKENIZER_UNICODE_VERSION: (u8, u8, u8) = char::UNICODE_VERSION;

/// Title tokens: lowercase, maximal runs of alphanumeric chars, each cut to at
/// most 64 bytes on a char boundary; sorted and deduplicated. The writer and
/// the query side both use this function.
pub fn tokenize(s: &str) -> Vec<String> {
    fn flush(cur: &mut String, out: &mut BTreeSet<String>) {
        if cur.is_empty() {
            return;
        }
        while cur.len() > MAX_TERM_BYTES {
            cur.pop();
        }
        out.insert(std::mem::take(cur));
    }
    let mut out = BTreeSet::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            cur.extend(c.to_lowercase());
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(tokenize("The Red-Fox, the FOX!"), vec!["fox", "red", "the"]);
        assert_eq!(tokenize("Ärger über Straße"), vec!["straße", "ärger", "über"]);
        assert!(tokenize("  --!! ").is_empty());
        let long = "é".repeat(40); // 80 bytes
        let t = tokenize(&long);
        assert_eq!(t[0].len(), 64);
        assert!(t[0].is_char_boundary(t[0].len()));
    }
}
