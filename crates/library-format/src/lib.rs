//! Unsigned, network-free metadata snapshots. Digests detect damage, not forgery.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Format written by this crate: one zstd stream of the version 1 byte stream.
pub const VERSION: u32 = 2;
/// Uncompressed JSON lines. Still read, no longer written by the crawler.
pub const PLAIN_VERSION: u32 = 1;
const ZSTD_LEVEL: i32 = 3;
/// File name a head of `version` must name for `sweep`.
pub fn snapshot_name(version: u32, sweep: &str) -> Option<String> {
    match version {
        PLAIN_VERSION => Some(format!("{sweep}.jsonl")),
        VERSION => Some(format!("{sweep}.jsonl.zst")),
        _ => None,
    }
}
pub const NORMALIZATION_VERSION: u32 = 2;
pub mod language;
pub const FIELD_BYTES: usize = 65536;
pub const LIST_VALUES: usize = 256;
pub const IDENTIFIER_BYTES: usize = 4096;
pub const DESCRIPTION_BYTES: usize = 4096;
const ROW_BYTES: u64 = 80 * 1024 * 1024;
const MAGIC: &[u8] = b"WORLD TREE UNSIGNED LIBRARY 1\n";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub requested: bool,
    pub present: bool,
    pub malformed: bool,
    pub clipped: bool,
    pub values: Vec<String>,
}

pub fn clip(value: &str, limit: usize) -> (&str, bool) {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (&value[..end], end < value.len())
}

impl Field {
    pub fn source(value: Option<&serde_json::Value>, requested: bool) -> Self {
        let mut out = Self {
            requested,
            ..Self::default()
        };
        if !requested {
            return out;
        }
        let values = match value {
            None | Some(serde_json::Value::Null) => return out,
            Some(serde_json::Value::String(s)) => vec![s.as_str()],
            Some(serde_json::Value::Array(a)) => {
                out.clipped = a.len() > LIST_VALUES;
                if a.iter().any(|v| !v.is_string()) {
                    out.malformed = true;
                    return out;
                }
                a.iter()
                    .take(LIST_VALUES)
                    .filter_map(|v| v.as_str())
                    .collect()
            }
            _ => {
                out.malformed = true;
                return out;
            }
        };
        out.present = true;
        for value in values {
            let (s, clipped) = clip(value, FIELD_BYTES);
            out.clipped |= clipped;
            out.values.push(s.to_owned());
        }
        out
    }
    pub fn description(value: Option<&serde_json::Value>, requested: bool) -> Self {
        if requested && value.is_some_and(|v| !v.is_null() && !v.is_string()) {
            return Self {
                requested,
                malformed: true,
                ..Self::default()
            };
        }
        let mut out = Self::source(value, requested);
        if !out.present {
            return out;
        }
        let html = scraper::Html::parse_fragment(&out.values[0]);
        // Text nodes under script/style must never become search evidence.
        let mut text = String::new();
        for node in html.tree.nodes() {
            if let scraper::node::Node::Text(t) = node.value() {
                if node.ancestors().any(|a| matches!(a.value(), scraper::node::Node::Element(e) if matches!(e.name(), "script" | "style"))) { continue; }
                text.push_str(t);
                text.push(' ');
            }
        }
        let plain = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (bounded, clipped) = clip(&plain, DESCRIPTION_BYTES);
        out.clipped |= clipped;
        out.values = vec![bounded.to_owned()];
        out
    }
    pub fn normalized(&self) -> Vec<String> {
        let mut out = Vec::new();
        for v in &self.values {
            let v = v.trim();
            if !v.is_empty() && !out.iter().any(|x| x == v) {
                out.push(v.to_owned());
            }
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Row {
    pub identifier: String,
    pub btih: [u8; 20],
    pub source_updated: Field,
    pub creator: Field,
    pub subject: Field,
    pub date: Field,
    pub language: Field,
    pub description: Field,
}
impl Row {
    pub fn binds(&self, identifier: &str, btih: &[u8; 20]) -> bool {
        self.identifier == identifier && self.btih == *btih
    }
    pub fn year(&self) -> Option<u16> {
        let dates = self.date.normalized();
        let mut years = dates.iter().map(|s| year(s));
        let first = years.next()??;
        if years.all(|v| v == Some(first)) {
            Some(first)
        } else {
            None
        }
    }
    pub fn languages(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for value in &self.language.values {
            let Some(code) = language::code(value) else {
                continue;
            };
            if !out.contains(&code) {
                out.push(code);
            }
        }
        out
    }
}
fn year(s: &str) -> Option<u16> {
    if !s.is_ascii() || s.len() < 4 || !s.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let y: u16 = s[..4].parse().ok()?;
    if y == 0 {
        return None;
    }
    if s.len() == 4 {
        return Some(y);
    }
    if s.len() < 7 || &s[4..5] != "-" {
        return None;
    }
    let m: u16 = s[5..7].parse().ok()?;
    if !(1..=12).contains(&m) {
        return None;
    }
    if s.len() == 7 {
        return Some(y);
    }
    if s.len() < 10 || &s[7..8] != "-" {
        return None;
    }
    let d: u16 = s[8..10].parse().ok()?;
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let max = match m {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if d == 0 || d > max {
        return None;
    }
    if s.len() > 10 {
        // Conservatively accept only a complete UTC timestamp.
        let tail = &s[10..];
        if tail.len() != 10
            || !tail.starts_with('T')
            || !tail.ends_with('Z')
            || &tail[3..4] != ":"
            || &tail[6..7] != ":"
        {
            return None;
        }
        if tail[1..3].parse::<u8>().ok()? > 23
            || tail[4..6].parse::<u8>().ok()? > 59
            || tail[7..9].parse::<u8>().ok()? > 59
        {
            return None;
        }
    }
    Some(y)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Head {
    pub version: u32,
    pub lineage: String,
    pub sweep: String,
    pub generation: u64,
    pub query: String,
    pub projection: String,
    pub file: String,
    pub rows: u64,
    pub bytes: u64,
    pub sha256: String,
    pub counters: Counters,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Counters {
    pub skipped_bad: u64,
    pub skipped_btih: u64,
    pub absent: u64,
    pub malformed: u64,
    pub clipped: u64,
}
impl Counters {
    pub fn observe(&mut self, row: &Row) {
        for f in [
            &row.creator,
            &row.subject,
            &row.date,
            &row.language,
            &row.description,
        ] {
            self.absent += u64::from(f.requested && !f.present);
            self.malformed += u64::from(f.malformed);
            self.clipped += u64::from(f.clipped);
        }
    }
}
fn valid_row(row: &Row) -> bool {
    !row.identifier.is_empty()
        && row.identifier.len() <= IDENTIFIER_BYTES
        && [
            &row.source_updated,
            &row.creator,
            &row.subject,
            &row.date,
            &row.language,
            &row.description,
        ]
        .iter()
        .all(|f| {
            f.values.len() <= LIST_VALUES
                && f.values.iter().all(|s| s.len() <= FIELD_BYTES)
                && (f.requested || (!f.present && f.values.is_empty()))
                && (f.present || f.values.is_empty())
        })
        && row.description.values.len() <= 1
        && row
            .description
            .values
            .iter()
            .all(|s| s.len() <= DESCRIPTION_BYTES)
}
enum Sink {
    Plain(File),
    Zstd(zstd::Encoder<'static, File>),
}
impl Sink {
    fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
        match self {
            Sink::Plain(f) => f.write_all(bytes)?,
            Sink::Zstd(e) => e.write_all(bytes)?,
        }
        Ok(())
    }
}
/// JSON lines have fixed schema and bounded rows. Digest covers magic and all rows as written
/// before compression, so it does not depend on the stored form.
pub struct SnapshotWriter {
    file: Sink,
    hash: Sha256,
    rows: u64,
    last: String,
}
impl SnapshotWriter {
    /// Version 1: uncompressed. For fixtures and compatibility tests.
    pub fn new(file: File) -> Result<Self> {
        Self::start(Sink::Plain(file))
    }
    /// Version 2: one zstd stream.
    pub fn compressed(file: File) -> Result<Self> {
        Self::start(Sink::Zstd(zstd::Encoder::new(file, ZSTD_LEVEL)?))
    }
    fn start(mut file: Sink) -> Result<Self> {
        file.write_all(MAGIC)?;
        let mut hash = Sha256::new();
        hash.update(MAGIC);
        Ok(Self {
            file,
            hash,
            rows: 0,
            last: String::new(),
        })
    }
    pub fn push(&mut self, row: &Row) -> Result<()> {
        if !valid_row(row) || row.identifier <= self.last {
            bail!("invalid or unordered library row");
        }
        let mut bytes = serde_json::to_vec(row)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > ROW_BYTES {
            bail!("library row exceeds codec bound");
        }
        self.file.write_all(&bytes)?;
        self.hash.update(&bytes);
        self.rows += 1;
        self.last.clone_from(&row.identifier);
        Ok(())
    }
    /// Rows, stored file length and digest of the uncompressed stream.
    pub fn finish(self) -> Result<(u64, u64, String)> {
        let file = match self.file {
            Sink::Plain(f) => f,
            Sink::Zstd(e) => e.finish()?,
        };
        file.sync_all()?;
        let stored = file.metadata()?.len();
        Ok((self.rows, stored, format!("{:x}", self.hash.finalize())))
    }
}
type Rows = Box<dyn BufRead + Send>;
/// Decoded row stream over a second handle to the same open file, positioned at its start.
fn rows(file: &File, version: u32) -> Result<Rows> {
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(0))?;
    Ok(match version {
        PLAIN_VERSION => Box::new(BufReader::new(file)),
        _ => Box::new(BufReader::new(zstd::Decoder::new(file)?)),
    })
}
fn line(reader: &mut Rows) -> Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let n = reader.take(ROW_BYTES + 1).read_until(b'\n', &mut bytes)?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > ROW_BYTES || !bytes.ends_with(b"\n") {
        bail!("oversize or torn library row");
    }
    Ok(Some(bytes))
}
/// Opens one immutable file, verifies it completely, then rewinds that same handle.
pub struct Reader {
    reader: Rows,
    pub head: Head,
}
impl Reader {
    pub fn open(dir: &Path) -> Result<Self> {
        let file = File::open(dir.join("library.json"))?;
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 * 1024 {
            bail!("oversize library head");
        }
        let head: Head = serde_json::from_slice(&bytes).context("invalid library head")?;
        Self::from_head(dir, head)
    }
    pub fn from_head(dir: &Path, head: Head) -> Result<Self> {
        if snapshot_name(head.version, &head.sweep).as_deref() != Some(head.file.as_str())
            || head.sweep.is_empty()
            || !head.sweep.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(head.projection.as_str(), "short" | "prose")
        {
            bail!("unsupported or unsafe library head");
        }
        let file = File::open(dir.join("snapshots").join(&head.file))?;
        if file.metadata()?.len() != head.bytes {
            bail!("library snapshot length mismatch");
        }
        let mut reader = rows(&file, head.version)?;
        let magic = line(&mut reader)?.context("missing library magic")?;
        if magic != MAGIC {
            bail!("unsupported library snapshot");
        }
        let mut hash = Sha256::new();
        hash.update(&magic);
        let mut count = 0;
        let mut last = String::new();
        while let Some(bytes) = line(&mut reader)? {
            hash.update(&bytes);
            let row: Row = serde_json::from_slice(&bytes)?;
            if !valid_row(&row) || row.identifier <= last {
                bail!("invalid library ordering or row");
            }
            last = row.identifier;
            count += 1;
        }
        if count != head.rows || format!("{:x}", hash.finalize()) != head.sha256 {
            bail!("library snapshot digest/count mismatch");
        }
        // Same open file, decoded again from the start; skip the magic already verified.
        // Release the verification decoder first so only one decode window is held.
        drop(reader);
        let mut reader = rows(&file, head.version)?;
        line(&mut reader)?.context("missing library magic")?;
        Ok(Self { reader, head })
    }
    pub fn next_row(&mut self) -> Result<Option<Row>> {
        line(&mut self.reader)?
            .map(|b| serde_json::from_slice(&b).map_err(Into::into))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn row() -> Row {
        Row {
            identifier: "a".into(),
            btih: [1; 20],
            source_updated: Field::default(),
            creator: Field::default(),
            subject: Field::default(),
            date: Field::default(),
            language: Field::default(),
            description: Field::default(),
        }
    }
    #[test]
    fn aliases_years_and_unknown_evidence() {
        let mut r = row();
        r.language = Field::source(
            Some(&json!(["eng", "English", "ara", "Arabic", "unknown"])),
            true,
        );
        assert_eq!(r.languages(), vec!["en", "ar"]);
        assert_eq!(r.language.values.last().unwrap(), "unknown");
        for (date, want) in [
            ("1979", Some(1979)),
            ("2000-02-29", Some(2000)),
            ("1900-02-29", None),
            ("1979-13", None),
            ("c1979", None),
            ("1979-01-01T12:34:56Z", Some(1979)),
            ("1979-01-01 rubbish", None),
        ] {
            r.date = Field::source(Some(&json!(date)), true);
            assert_eq!(r.year(), want, "{date}");
        }
        r.date = Field::source(Some(&json!(["1979", "1980"])), true);
        assert_eq!(r.year(), None);
    }
    #[test]
    fn description_html_states_and_source_caps() {
        let f = Field::description(
            Some(&json!(
                "<p>A &amp; B</p><script>secret</script><style>hidden</style>"
            )),
            true,
        );
        assert_eq!(f.values, vec!["A & B"]);
        assert!(!Field::description(None, true).present);
        assert!(!Field::description(None, false).requested);
        assert!(Field::description(Some(&json!(["bad"])), true).malformed);
        let f = Field::source(Some(&json!("é".repeat(FIELD_BYTES))), true);
        assert!(f.clipped);
        assert_eq!(f.values[0].len(), FIELD_BYTES);
    }
    #[test]
    fn reader_verifies_before_yield_and_rejects_order() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("snapshots")).unwrap();
        let mut w = SnapshotWriter::new(File::create(d.path().join("snapshots/ab.jsonl")).unwrap())
            .unwrap();
        w.push(&row()).unwrap();
        assert!(w.push(&row()).is_err());
        let (rows, bytes, sha256) = w.finish().unwrap();
        let head = Head {
            version: PLAIN_VERSION,
            lineage: "cd".into(),
            sweep: "ab".into(),
            generation: 1,
            query: "*:*".into(),
            projection: "short".into(),
            file: "ab.jsonl".into(),
            rows,
            bytes,
            sha256,
            counters: Counters::default(),
        };
        let mut reader = Reader::from_head(d.path(), head.clone()).unwrap();
        assert_eq!(reader.next_row().unwrap(), Some(row()));
        assert!(reader.next_row().unwrap().is_none());
        let mut corrupt = head;
        corrupt.sha256 = "wrong".into();
        assert!(Reader::from_head(d.path(), corrupt).is_err());
    }
    fn many(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| {
                let mut r = row();
                r.identifier = format!("item-{i:06}");
                r.creator = Field::source(Some(&json!(["Adams, Douglas", "BBC Radio"])), true);
                r.subject = Field::source(Some(&json!("science fiction; radio drama")), true);
                r
            })
            .collect()
    }
    fn write(dir: &Path, version: u32, rows: &[Row]) -> Head {
        std::fs::create_dir_all(dir.join("snapshots")).unwrap();
        let file = snapshot_name(version, "ab").unwrap();
        let f = File::create(dir.join("snapshots").join(&file)).unwrap();
        let mut w = if version == VERSION {
            SnapshotWriter::compressed(f).unwrap()
        } else {
            SnapshotWriter::new(f).unwrap()
        };
        for r in rows {
            w.push(r).unwrap();
        }
        let (rows, bytes, sha256) = w.finish().unwrap();
        Head {
            version,
            lineage: "cd".into(),
            sweep: "ab".into(),
            generation: 1,
            query: "*:*".into(),
            projection: "short".into(),
            file,
            rows,
            bytes,
            sha256,
            counters: Counters::default(),
        }
    }
    fn read_all(dir: &Path, head: Head) -> Vec<Row> {
        let mut r = Reader::from_head(dir, head).unwrap();
        let mut out = Vec::new();
        while let Some(row) = r.next_row().unwrap() {
            out.push(row);
        }
        out
    }
    #[test]
    fn compressed_round_trip_keeps_digest_and_shrinks() {
        let (plain, packed) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let rows = many(2000);
        let one = write(plain.path(), PLAIN_VERSION, &rows);
        let two = write(packed.path(), VERSION, &rows);
        assert_eq!(one.sha256, two.sha256);
        assert_eq!(one.rows, two.rows);
        assert!(two.bytes * 4 < one.bytes, "{} vs {}", two.bytes, one.bytes);
        assert_eq!(two.file, "ab.jsonl.zst");
        assert_eq!(read_all(plain.path(), one), rows);
        assert_eq!(read_all(packed.path(), two), rows);
    }
    #[test]
    fn damaged_compressed_stream_yields_nothing() {
        let d = tempfile::tempdir().unwrap();
        let head = write(d.path(), VERSION, &many(2000));
        let path = d.path().join("snapshots").join(&head.file);
        let good = std::fs::read(&path).unwrap();
        // Same length, altered payload.
        let mut flipped = good.clone();
        let at = flipped.len() / 2;
        flipped[at] ^= 0x55;
        std::fs::write(&path, &flipped).unwrap();
        assert!(Reader::from_head(d.path(), head.clone()).is_err());
        // Truncated: the stored length no longer matches.
        std::fs::write(&path, &good[..good.len() - 7]).unwrap();
        assert!(Reader::from_head(d.path(), head.clone()).is_err());
        // Truncated with a head that names the shorter length: the stream is incomplete.
        let mut short = head.clone();
        short.bytes -= 7;
        assert!(Reader::from_head(d.path(), short).is_err());
        // A version 2 head must not name the uncompressed file, nor the reverse.
        let mut wrong = head;
        wrong.file = "ab.jsonl".into();
        assert!(Reader::from_head(d.path(), wrong).is_err());
    }
}
