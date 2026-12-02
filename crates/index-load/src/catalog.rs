//! Synthetic records. Identifiers and infohashes are pure functions of the index.

use index_format::Record;

const MEDIA: [&str; 5] = ["texts", "movies", "audio", "image", "etree"];
const COLLECTIONS: [&str; 3] = ["opensource", "community", "texts"];

#[derive(Clone, Copy)]
pub enum TitleKind {
    Base,
    Delta1,
    Delta2,
}

pub fn identifier(index: u64) -> String {
    format!("r{index:010}")
}

pub fn miss_identifier(index: u64) -> String {
    format!("m{index:010}")
}

pub fn token(index: u64) -> String {
    format!("t{index:010}")
}

pub fn title(index: u64, kind: TitleKind) -> String {
    let mark = match kind {
        TitleKind::Base => "item",
        TitleKind::Delta1 => "delta1 item",
        TitleKind::Delta2 => "delta2 item",
    };
    format!(
        "mirror {mark} {} synthetic load title for a small public index",
        token(index)
    )
}

/// First 8 bytes are the index, so hashes of distinct indexes never collide.
pub fn infohash(index: u64) -> [u8; 20] {
    let mut hash = [0u8; 20];
    hash[..8].copy_from_slice(&index.to_be_bytes());
    let mut x = splitmix(index ^ 0xA5A5_A5A5_5EED_7A21);
    for byte in &mut hash[8..] {
        x = splitmix(x);
        *byte = (x >> 24) as u8;
    }
    hash
}

/// Not a stored hash: the index field is `u64::MAX`.
pub fn miss_infohash(index: u64) -> [u8; 20] {
    let mut hash = infohash(index);
    hash[..8].copy_from_slice(&u64::MAX.to_be_bytes());
    hash
}

pub fn record(index: u64, kind: TitleKind) -> Record {
    let media = MEDIA[(index as usize) % MEDIA.len()];
    let collection = COLLECTIONS[(index as usize) % COLLECTIONS.len()];
    Record {
        identifier: identifier(index),
        infohash: infohash(index),
        title: title(index, kind),
        size: 1_048_576 + (index % 50_000) * 1024,
        mediatype: media.to_string(),
        collections: vec![collection.to_string()],
    }
}

pub fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub fn uniform_index(slot: u64, n: u64, seed: u64, salt: u64) -> u64 {
    debug_assert!(n > 0);
    splitmix(slot ^ seed ^ salt) % n
}

/// 90% in `0..min(1024, n)`, the rest uniform over `n`.
pub fn skewed_index(slot: u64, n: u64, seed: u64, salt: u64) -> u64 {
    let x = splitmix(slot ^ seed.rotate_left(1) ^ salt);
    let hot = n.min(crate::plan::SKEW_HOT);
    if x % 10 < 9 {
        x % hot
    } else {
        splitmix(x) % n
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(H[(b >> 4) as usize] as char);
        out.push(H[(b & 15) as usize] as char);
    }
    out
}

/// Percent-encode every byte. `+` would be a space on the tracker, so it is never used.
pub fn percent(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes {
        out.push('%');
        out.push(H[(b >> 4) as usize] as char);
        out.push(H[(b & 15) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{DEFAULT_DELTA, DEFAULT_RECORDS, DEFAULT_SUCCESSOR, STRIDE};
    use index_format::tokenize;

    #[test]
    fn titles_are_about_70_chars_and_carry_both_tokens() {
        let t = title(42, TitleKind::Base);
        assert!((60..=80).contains(&t.len()), "len {}", t.len());
        let tokens = tokenize(&t);
        assert!(tokens.iter().any(|s| s == "mirror"));
        assert!(tokens.iter().any(|s| s == "t0000000042"));
        let d = title(42, TitleKind::Delta1);
        assert!(tokenize(&d).iter().any(|s| s == "delta1"));
        assert!(tokenize(&d).iter().any(|s| s == "t0000000042"));
    }

    #[test]
    fn identifiers_and_hashes_are_unique_and_ordered() {
        let mut prev = identifier(0);
        for i in 1..1000 {
            let id = identifier(i);
            assert!(id.as_bytes() > prev.as_bytes());
            prev = id;
            assert_ne!(infohash(i), infohash(i - 1));
            assert_ne!(miss_infohash(i), infohash(i));
            assert_ne!(&miss_infohash(i)[..8], &infohash(i)[..8]);
        }
        assert!(miss_identifier(0).starts_with('m'));
    }

    #[test]
    fn default_deltas_fit_and_stay_sorted() {
        let last = (DEFAULT_DELTA - 1) * STRIDE;
        assert!(last < DEFAULT_RECORDS);
        let succ = 1 + (DEFAULT_SUCCESSOR - 1) * STRIDE;
        assert!(succ < DEFAULT_RECORDS);
        let mut prev = 0u64;
        for k in 0..100 {
            let id = k * STRIDE;
            assert!(id > prev || k == 0);
            prev = id;
        }
    }

    #[test]
    fn skew_stays_near_90_percent_hot() {
        let n = 10_000u64;
        let hot = crate::plan::SKEW_HOT;
        let mut in_hot = 0u64;
        for slot in 0..10_000 {
            if skewed_index(slot, n, crate::plan::DEFAULT_SEED, 1) < hot {
                in_hot += 1;
            }
        }
        assert!((8_500..9_500).contains(&in_hot), "{in_hot}");
    }

    #[test]
    fn percent_encoding_never_uses_plus() {
        let raw = [0u8, b' ', b'+', 0xff, b'A'];
        let enc = percent(&raw);
        assert!(!enc.contains('+'));
        assert!(enc.contains("%20"));
        assert!(enc.contains("%2B"));
        assert_eq!(percent(&[0u8; 20]).len(), 60);
    }
}
