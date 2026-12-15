//! Normalize scrape items into index records, and the on-disk record codec.

use std::io::{self, Read, Write};

use index_format::{Entry, Record};
use serde_json::Value;

/// A kept item plus the timestamp used only as the refresh watermark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRecord {
    pub identifier: String,
    pub infohash: [u8; 20],
    pub title: String,
    pub size: u64,
    pub mediatype: String,
    pub collections: Vec<String>,
    pub updated_unix: u64,
}

impl StoredRecord {
    pub fn entry(&self) -> Entry {
        Entry::Live(Record {
            identifier: self.identifier.clone(),
            infohash: self.infohash,
            title: self.title.clone(),
            size: self.size,
            mediatype: self.mediatype.clone(),
            collections: self.collections.clone(),
        })
    }

    pub fn mem_size(&self) -> u64 {
        let cols: usize = self.collections.iter().map(String::len).sum();
        (self.identifier.len() + self.title.len() + self.mediatype.len() + cols + 64) as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Bad,
    NoBtih,
    Oversize,
}

/// Turn one JSON item into a record that fits `chunk_size`, or a skip reason.
pub fn normalize_item(item: &Value, chunk_size: u32) -> std::result::Result<StoredRecord, Skip> {
    if chunk_size < 5 {
        return Err(Skip::Oversize);
    }
    let Some(obj) = item.as_object() else {
        return Err(Skip::Bad);
    };
    let identifier = match obj.get("identifier") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err(Skip::Bad),
    };
    let btih = match obj.get("btih") {
        Some(Value::String(s)) => s,
        Some(Value::Null) | None => return Err(Skip::NoBtih),
        Some(_) => return Err(Skip::Bad),
    };
    let Some(infohash) = parse_btih(btih) else {
        return Err(Skip::NoBtih);
    };
    let size = match obj.get("item_size") {
        Some(v) => match json_u64(v) {
            Some(n) => n,
            None => return Err(Skip::Bad),
        },
        None => return Err(Skip::Bad),
    };
    let title = optional_string(obj.get("title"))?;
    let mediatype = optional_string(obj.get("mediatype"))?;
    let collections = collections_of(obj.get("collection"))?;
    let updated_unix = item_updated(
        obj.get("oai_updatedate"),
        obj.get("publicdate"),
        obj.get("addeddate"),
    );
    let mut rec = StoredRecord {
        identifier,
        infohash,
        title,
        size,
        mediatype,
        collections,
        updated_unix,
    };
    fit_record(&mut rec, chunk_size)?;
    Ok(rec)
}

fn optional_string(v: Option<&Value>) -> std::result::Result<String, Skip> {
    match v {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(Skip::Bad),
    }
}

fn collections_of(v: Option<&Value>) -> std::result::Result<Vec<String>, Skip> {
    let mut out = Vec::new();
    match v {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => {
            if !s.starts_with("fav-") {
                out.push(s.clone());
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(Skip::Bad);
                };
                if !s.starts_with("fav-") {
                    out.push(s.to_string());
                }
            }
        }
        Some(_) => return Err(Skip::Bad),
    }
    out.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    out.dedup();
    Ok(out)
}

fn item_updated(oai: Option<&Value>, public: Option<&Value>, added: Option<&Value>) -> u64 {
    let mut max = 0u64;
    if let Some(Value::Array(items)) = oai {
        for item in items {
            if let Some(s) = item.as_str() {
                if let Some(t) = parse_timestamp(s) {
                    max = max.max(t);
                }
            }
        }
    } else if let Some(Value::String(s)) = oai {
        if let Some(t) = parse_timestamp(s) {
            max = t;
        }
    }
    if max == 0 {
        for candidate in [public, added].into_iter().flatten() {
            if let Some(s) = candidate.as_str() {
                if let Some(t) = parse_timestamp(s) {
                    return t;
                }
            }
        }
    }
    max
}

fn json_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                return Some(u);
            }
            if let Some(i) = n.as_i64() {
                return u64::try_from(i).ok();
            }
            let f = n.as_f64()?;
            if f < 0.0 || !f.is_finite() || f.fract() != 0.0 {
                return None;
            }
            Some(f as u64)
        }
        _ => None,
    }
}

fn parse_btih(s: &str) -> Option<[u8; 20]> {
    hex_decode_fixed(s)
}

pub fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0xf) as usize] as char);
    }
    s
}

pub fn hex_decode_fixed<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 {
        return None;
    }
    let b = s.as_bytes();
    let mut out = [0u8; N];
    for (byte, pair) in out.iter_mut().zip(b.chunks_exact(2)) {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        *byte = (hi << 4) | lo;
    }
    Some(out)
}

/// Byte length of a live record, matching `index_format`'s private encoder.
pub fn encoded_len(rec: &StoredRecord) -> usize {
    1 + str_len(&rec.identifier)
        + 20
        + str_len(&rec.title)
        + leb_len(rec.size)
        + str_len(&rec.mediatype)
        + leb_len(rec.collections.len() as u64)
        + rec.collections.iter().map(|c| str_len(c)).sum::<usize>()
}

fn leb_len(mut v: u64) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

fn str_len(s: &str) -> usize {
    leb_len(s.len() as u64) + s.len()
}

fn fit_record(rec: &mut StoredRecord, chunk_size: u32) -> std::result::Result<(), Skip> {
    let limit = chunk_size as usize;
    while encoded_len(rec) + 5 > limit {
        if rec.title.pop().is_some() {
            continue;
        }
        if rec.collections.pop().is_some() {
            continue;
        }
        return Err(Skip::Oversize);
    }
    Ok(())
}

/// Parse an ISO-8601 timestamp into unix seconds. Date-only values are UTC
/// midnight. A missing zone is UTC.
pub fn parse_timestamp(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() < 10 {
        return None;
    }
    let y: i32 = s.get(0..4)?.parse().ok()?;
    if s.as_bytes().get(4) != Some(&b'-') {
        return None;
    }
    let month: u32 = s.get(5..7)?.parse().ok()?;
    if s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let day: u32 = s.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut hour = 0u32;
    let mut minute = 0u32;
    let mut second = 0u32;
    let mut rest = &s[10..];
    if rest.starts_with('T') || rest.starts_with(' ') {
        rest = rest.get(1..)?;
        if rest.len() < 8 {
            return None;
        }
        hour = rest.get(0..2)?.parse().ok()?;
        if rest.as_bytes().get(2) != Some(&b':') {
            return None;
        }
        minute = rest.get(3..5)?.parse().ok()?;
        if rest.as_bytes().get(5) != Some(&b':') {
            return None;
        }
        second = rest.get(6..8)?.parse().ok()?;
        rest = &rest[8..];
        if rest.starts_with('.') {
            let digits = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            rest = &rest[1 + digits..];
        }
    }
    let mut offset: i64 = 0;
    if !rest.is_empty() {
        if rest == "Z" || rest == "z" {
        } else if rest.starts_with('+') || rest.starts_with('-') {
            let sign: i64 = if rest.starts_with('+') { 1 } else { -1 };
            let body = &rest[1..];
            let (oh, om) = if body.len() == 5 && body.as_bytes().get(2) == Some(&b':') {
                (
                    body.get(0..2)?.parse::<i64>().ok()?,
                    body.get(3..5)?.parse::<i64>().ok()?,
                )
            } else if body.len() == 4 {
                (
                    body.get(0..2)?.parse::<i64>().ok()?,
                    body.get(2..4)?.parse::<i64>().ok()?,
                )
            } else {
                return None;
            };
            if oh > 23 || om > 59 {
                return None;
            }
            offset = sign * (oh * 3600 + om * 60);
        } else {
            return None;
        }
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(y, month, day)?;
    let unix =
        days * 86400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second) - offset;
    u64::try_from(unix).ok()
}

pub fn unix_to_date(unix: u64) -> String {
    let (y, m, d) = civil_from_days(i64::try_from(unix / 86400).unwrap_or(i64::MAX));
    format!("{y:04}-{m:02}-{d:02}")
}

fn days_from_civil(mut y: i32, m: u32, d: u32) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    y -= i32::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = u64::try_from(y - era * 400).ok()?;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + u64::from(doy);
    Some(i64::from(era) * 146_097 + i64::try_from(doe).ok()? - 719_468)
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = u64::try_from(z - era * 146_097).unwrap_or(0);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (
        i32::try_from(y).unwrap_or(0),
        u32::try_from(m).unwrap_or(0),
        u32::try_from(d).unwrap_or(0),
    )
}

const MAX_FIELD: usize = 16 * 1024 * 1024;

pub fn write_record(w: &mut impl Write, rec: &StoredRecord) -> io::Result<()> {
    write_str(w, &rec.identifier)?;
    w.write_all(&rec.infohash)?;
    write_str(w, &rec.title)?;
    w.write_all(&rec.size.to_le_bytes())?;
    write_str(w, &rec.mediatype)?;
    let n = u32::try_from(rec.collections.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "too many collections"))?;
    w.write_all(&n.to_le_bytes())?;
    for c in &rec.collections {
        write_str(w, c)?;
    }
    w.write_all(&rec.updated_unix.to_le_bytes())?;
    Ok(())
}

pub fn read_record(r: &mut impl Read) -> io::Result<StoredRecord> {
    let identifier = read_string(r)?;
    let mut infohash = [0u8; 20];
    r.read_exact(&mut infohash)?;
    let title = read_string(r)?;
    let mut size_b = [0u8; 8];
    r.read_exact(&mut size_b)?;
    let size = u64::from_le_bytes(size_b);
    let mediatype = read_string(r)?;
    let n = read_u32(r)? as usize;
    if n > 100_000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many collections",
        ));
    }
    let mut collections = Vec::with_capacity(n);
    for _ in 0..n {
        collections.push(read_string(r)?);
    }
    let mut up = [0u8; 8];
    r.read_exact(&mut up)?;
    Ok(StoredRecord {
        identifier,
        infohash,
        title,
        size,
        mediatype,
        collections,
        updated_unix: u64::from_le_bytes(up),
    })
}

fn write_str(w: &mut impl Write, s: &str) -> io::Result<()> {
    let b = s.as_bytes();
    let n = u32::try_from(b.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "string too long"))?;
    w.write_all(&n.to_le_bytes())?;
    w.write_all(b)?;
    Ok(())
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_string(r: &mut impl Read) -> io::Result<String> {
    let n = read_u32(r)? as usize;
    if n > MAX_FIELD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "string too long",
        ));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    String::from_utf8(b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use index_format::{BuildConfig, MemStore, SegmentBuilder, DEFAULT_CHUNK_SIZE};

    fn length_agrees_with_builder() -> anyhow::Result<()> {
        let cs = DEFAULT_CHUNK_SIZE.min(16 * 1024);
        let mut lo = 0usize;
        let mut hi = cs as usize;
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if builder_accepts(mid, cs) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut lo2 = 0usize;
        let mut hi2 = cs as usize;
        while lo2 < hi2 {
            let mid = (lo2 + hi2).div_ceil(2);
            if our_accepts(mid, cs) {
                lo2 = mid;
            } else {
                hi2 = mid - 1;
            }
        }
        if lo != lo2 {
            return Err(anyhow!(
                "encoded length disagrees with SegmentBuilder: builder {lo}, local {lo2}"
            ));
        }
        Ok(())
    }

    fn sample(title_len: usize) -> StoredRecord {
        StoredRecord {
            identifier: "item-length".to_string(),
            infohash: [0x11; 20],
            title: "y".repeat(title_len),
            size: 123_456,
            mediatype: "movies".to_string(),
            collections: vec!["opensource".to_string(), "prelinger".to_string()],
            updated_unix: 0,
        }
    }

    fn our_accepts(title_len: usize, cs: u32) -> bool {
        let rec = sample(title_len);
        encoded_len(&rec) + 5 <= cs as usize
    }

    fn builder_accepts(title_len: usize, cs: u32) -> bool {
        let rec = sample(title_len);
        let cfg = BuildConfig {
            chunk_size: cs,
            max_entries: 8,
        };
        let mut store = MemStore::new();
        let mut b = match SegmentBuilder::new(cfg, 1, &mut store) {
            Ok(b) => b,
            Err(_) => return false,
        };
        b.push(rec.entry()).is_ok()
    }

    #[test]
    fn dates_round_trip_and_parse_zulu() {
        assert_eq!(unix_to_date(0), "1970-01-01");
        assert_eq!(unix_to_date(86_400), "1970-01-02");
        let t = parse_timestamp("2024-06-01T00:00:00Z").unwrap();
        assert_eq!(unix_to_date(t), "2024-06-01");
        assert_eq!(parse_timestamp("2024-06-01"), Some(t));
        assert!(parse_timestamp("not-a-date").is_none());
    }

    #[test]
    fn encoded_length_matches_the_segment_builder() {
        length_agrees_with_builder().unwrap();
    }

    #[test]
    fn shrink_boundary_math() {
        assert!(!crate::publish::below_min(10, 9, 90));
        assert!(crate::publish::below_min(10, 8, 90));
        assert!(!crate::publish::below_min(0, 0, 90));
        assert!(crate::publish::below_min(10, 0, 90));
    }
}
