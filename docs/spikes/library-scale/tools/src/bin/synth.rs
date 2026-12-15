//! Write a catalogue-scale unsigned library snapshot for the capacity trial.
//!
//! One row per signed catalogue record, in catalogue order. A record that the
//! recorded Archive sample observed keeps its own real row. Every other record
//! borrows the metadata of a real sampled row of the same mediatype, chosen by a
//! hash of its identifier, and is rebound to the record's identifier and
//! infohash. Rows are dropped, given a wrong infohash, or accompanied by an
//! orphan at the per-million rates given, so the build sees the absent,
//! mismatch and orphan paths at their measured frequency.
//!
//! The result has real field lengths, coverage and vocabulary per mediatype,
//! but its vocabulary is bounded by the sample: rare terms are replicated
//! rather than new.
use anyhow::{bail, Context, Result};
use index_format::{chunk::ChunkId, VerifyingKey};
use index_server::{ranked::entries::Merged, AppState};
use library_format::{Counters, Field, Head, Reader, Row, PLAIN_VERSION as VERSION};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::PathBuf;

const PUBLISHER: &str = "e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772";
const MAGIC: &[u8] = b"WORLD TREE UNSIGNED LIBRARY 1\n";
const MARK: &str = ",\"source_updated\":";

fn fnv(s: &str, salt: u64) -> u64 {
    let mut h = 0xcbf29ce484222325u64 ^ salt.wrapping_mul(0x9e3779b97f4a7c15);
    for b in s.bytes() { h ^= u64::from(b); h = h.wrapping_mul(0x100000001b3); }
    h ^ (h >> 29)
}
struct Donor { tail: Box<str>, absent: u8, clipped: u8, malformed: u8 }
fn donor(row: &Row) -> Result<Donor> {
    let text = serde_json::to_string(row)?;
    let at = text.find(MARK).context("row layout")?;
    let mut c = Counters::default();
    c.observe(row);
    Ok(Donor { tail: text[at..].into(), absent: c.absent as u8, clipped: c.clipped as u8, malformed: c.malformed as u8 })
}
fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 11 { bail!("synth DATA SWEEPS IDS OUT PROJECTION GENERATION LINEAGE SALT ABSENT_PPM MISMATCH_PPM ORPHAN_PPM [LIMIT]"); }
    let (data, sweeps, ids, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]), &a[2], PathBuf::from(&a[3]));
    let prose = match a[4].as_str() { "prose" => true, "short" => false, _ => bail!("projection") };
    let generation: u64 = a[5].parse()?;
    let lineage = a[6].clone();
    let salt: u64 = a[7].parse()?;
    let (absent_ppm, mismatch_ppm, orphan_ppm): (u64, u64, u64) = (a[8].parse()?, a[9].parse()?, a[10].parse()?);
    let limit: u64 = a.get(11).map_or(Ok(u64::MAX), |v| v.parse())?;
    let mut medium_of: HashMap<String, String> = HashMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(ids)?).lines() {
        let line = line?;
        let mut p = line.split('\t');
        let (id, _, medium) = (p.next().unwrap(), p.next(), p.next().unwrap());
        medium_of.insert(id.to_owned(), medium.to_owned());
    }
    let mut pools: HashMap<String, Vec<Donor>> = HashMap::new();
    let mut own: HashMap<String, (usize, [u8; 20])> = HashMap::new();
    let mut everything: Vec<(String, usize)> = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(&sweeps)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with("-prose")) && p.join("library.json").exists()).collect();
    dirs.sort();
    for dir in dirs {
        let mut reader = Reader::open(&dir)?;
        while let Some(mut row) = reader.next_row()? {
            let Some(medium) = medium_of.get(&row.identifier) else { continue };
            if own.contains_key(&row.identifier) { continue; }
            if !prose { row.description = Field::default(); }
            let pool = pools.entry(medium.clone()).or_default();
            own.insert(row.identifier.clone(), (pool.len(), row.btih));
            everything.push((medium.clone(), pool.len()));
            pool.push(donor(&row)?);
        }
    }
    eprintln!("donors: {} rows in {} mediatypes", everything.len(), pools.len());
    if everything.is_empty() { bail!("no donors"); }
    let key = ChunkId::from_hex(PUBLISHER).context("key")?;
    let state = AppState::open(&data, VerifyingKey::from_bytes(&key.0)?, 64)?;
    let snap = state.current();
    let mut walk = Merged::new(&snap)?;
    std::fs::create_dir_all(out.join("snapshots"))?;
    let sweep = format!("{:016x}{:016x}", fnv(&lineage, generation), fnv(&a[4], salt));
    let path = out.join("snapshots").join(format!("{sweep}.jsonl"));
    let mut file = BufWriter::with_capacity(1 << 22, std::fs::File::create(&path)?);
    let mut hash = Sha256::new();
    file.write_all(MAGIC)?; hash.update(MAGIC);
    let (mut rows, mut bytes) = (0u64, MAGIC.len() as u64);
    let mut counters = Counters::default();
    let (mut real, mut dropped, mut flipped, mut orphans, mut records) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut line = String::with_capacity(8192);
    let mut sample = match std::env::var_os("SAMPLE_OUT") { Some(p) => Some(BufWriter::new(std::fs::File::create(p)?)), None => None };
    let mut emit = |id: &str, btih: &[u8; 20], d: &Donor, file: &mut BufWriter<std::fs::File>, hash: &mut Sha256| -> Result<()> {
        line.clear();
        line.push_str("{\"identifier\":");
        line.push_str(&serde_json::to_string(id)?);
        line.push_str(",\"btih\":[");
        for (i, b) in btih.iter().enumerate() { if i > 0 { line.push(','); } line.push_str(&b.to_string()); }
        line.push(']');
        line.push_str(&d.tail);
        line.push('\n');
        file.write_all(line.as_bytes())?; hash.update(line.as_bytes());
        rows += 1; bytes += line.len() as u64;
        counters.absent += u64::from(d.absent); counters.clipped += u64::from(d.clipped); counters.malformed += u64::from(d.malformed);
        if rows <= 2000 { let back: Row = serde_json::from_str(&line)?; if back.identifier != id || back.btih != *btih { bail!("layout check"); } }
        Ok(())
    };
    while let Some((r, _)) = walk.next_record()? {
        if records >= limit { break; }
        records += 1;
        let h = fnv(&r.identifier, salt);
        if let Some((slot, btih)) = own.get(&r.identifier) {
            real += 1;
            emit(&r.identifier, btih, &pools[&r.mediatype_or(&medium_of, &r.identifier)][*slot], &mut file, &mut hash)?;
        } else if h % 1_000_000 < absent_ppm {
            dropped += 1;
        } else {
            let d = match pools.get(&r.mediatype).filter(|p| !p.is_empty()) {
                Some(pool) => &pool[(h >> 20) as usize % pool.len()],
                None => { let (m, i) = &everything[(h >> 20) as usize % everything.len()]; &pools[m][*i] }
            };
            let mut btih = r.infohash;
            if (h >> 7) % 1_000_000 < mismatch_ppm { btih[0] ^= 0xff; flipped += 1; }
            emit(&r.identifier, &btih, d, &mut file, &mut hash)?;
            if records % 4001 == 0 { if let Some(w) = sample.as_mut() {
                writeln!(w, "{{\"identifier\":{},\"title\":{},\"mediatype\":{},\"bound\":{}{}", serde_json::to_string(&r.identifier)?, serde_json::to_string(&r.title)?, serde_json::to_string(&r.mediatype)?, btih == r.infohash, &d.tail)?;
            } }
        }
        if (h >> 13) % 1_000_000 < orphan_ppm {
            let (m, i) = &everything[(h >> 24) as usize % everything.len()];
            emit(&format!("{}!", r.identifier), &r.infohash, &pools[m][*i], &mut file, &mut hash)?;
            orphans += 1;
        }
    }
    drop(emit);
    if let Some(mut w) = sample { w.flush()?; }
    file.flush()?; file.into_inner()?.sync_all()?;
    let head = Head { version: VERSION, lineage, sweep: sweep.clone(), generation, query: "*:*".into(), projection: a[4].clone(), file: format!("{sweep}.jsonl"), rows, bytes, sha256: format!("{:x}", hash.finalize()), counters };
    std::fs::write(out.join("library.json.next"), serde_json::to_vec(&head)?)?;
    println!("{}", serde_json::json!({"records": records, "rows": rows, "bytes": bytes, "real_rows": real, "dropped": dropped, "mismatch": flipped, "orphans": orphans, "sweep": sweep, "generation": generation}));
    Ok(())
}
trait MediumOr { fn mediatype_or(&self, map: &HashMap<String, String>, id: &str) -> String; }
impl MediumOr for index_format::Record { fn mediatype_or(&self, map: &HashMap<String, String>, id: &str) -> String { map.get(id).cloned().unwrap_or_else(|| self.mediatype.clone()) } }
