//! A locally signed catalogue made of real records, with real lineage steps.
//!
//!   localcat create SRC OUT EVERY     every EVERY-th visible record of the mirrored catalogue
//!   localcat delta  SRC OUT EVERY N   append one delta: N retitled records and N new ones
//!   localcat rollup OUT               rewrite every visible record into fresh base segments
//!
//! The signing key is the fixed test key 7; nothing here can be mistaken for a production edition.
use anyhow::{anyhow, bail, Context, Result};
use index_format::{chunk::ChunkId, BuildConfig, Entry, Manifest, SegmentBuilder, SegmentDesc, SignedManifest, VerifyingKey};
use index_server::{ranked::entries::Merged, store::{install_manifest, Publisher}, testing::test_key, AppState};
use std::path::Path;

const PUBLISHER: &str = "e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772";
const CFG: BuildConfig = BuildConfig { chunk_size: 262_144, max_entries: 4_194_304 };

fn write(out: &Path, first_seq: u64, mut next: impl FnMut() -> Result<Option<Entry>>) -> Result<Vec<SegmentDesc>> {
    let publisher = Publisher::open(out)?;
    let (mut descs, mut seq) = (Vec::new(), first_seq);
    let mut pending = next()?;
    while pending.is_some() {
        let mut w = publisher.pack_writer(seq)?;
        let desc = {
            let mut b = SegmentBuilder::new(CFG, seq, &mut w).map_err(|e| anyhow!("{e}"))?;
            while !b.is_full() {
                match pending.take() { Some(e) => { b.push(e).map_err(|e| anyhow!("{e}"))?; pending = next()?; } None => break }
            }
            b.finish().map_err(|e| anyhow!("{e}"))?.context("empty segment")?
        };
        w.commit(&desc)?;
        descs.push(desc);
        seq += 1;
    }
    Ok(descs)
}
fn current(out: &Path) -> Result<(SignedManifest, Manifest)> {
    let signed = SignedManifest::from_bytes(std::fs::read(out.join("manifest.ixsm"))?)?;
    let manifest = signed.verify(&test_key(7).verifying_key())?;
    Ok((signed, manifest))
}
fn install(out: &Path, previous: Option<(&SignedManifest, &Manifest)>, segments: Vec<SegmentDesc>) -> Result<()> {
    let key = test_key(7);
    let m = match previous {
        Some((s, m)) => m.successor(s.id(), segments, m.created_unix + 1),
        None => { let mut m = Manifest::genesis(key.verifying_key().to_bytes(), CFG.chunk_size, 1_700_000_000); m.sequence = 1; m.segments = segments; m }
    };
    let signed = m.sign(&key).map_err(|e| anyhow!("{e}"))?;
    install_manifest(out, &signed, &key.verifying_key())?;
    println!("installed sequence {} with {} segments, {} entries; publisher {}", m.sequence, m.segments.len(),
        m.segments.iter().map(|s| u64::from(s.record_count)).sum::<u64>(), ChunkId(key.verifying_key().to_bytes()).to_hex());
    Ok(())
}
fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("create") | Some("delta") => {
            let (src, out, every) = (Path::new(&a[1]), Path::new(&a[2]), a[3].parse::<u64>()?);
            let key = ChunkId::from_hex(PUBLISHER).context("key")?;
            let state = AppState::open(src, VerifyingKey::from_bytes(&key.0)?, 64)?;
            let snap = state.current();
            let mut walk = Merged::new(&snap)?;
            let mut n = 0u64;
            if a[0] == "create" {
                std::fs::create_dir_all(out)?;
                let segs = write(out, 1, || { while let Some((r, _)) = walk.next_record()? { n += 1; if n % every == 0 { return Ok(Some(Entry::Live(r))); } } Ok(None) })?;
                install(out, None, segs)
            } else {
                // Offset 0 of each stride already exists (retitle it); offset 1 is a new identifier.
                let want = a[4].parse::<u64>()?;
                let stride = (90_000_000 / every / want).max(1) * every;
                let (signed, manifest) = current(out)?;
                let stamp = manifest.sequence + 1;
                let (mut made, mut held): (u64, Option<Entry>) = (0, None);
                let segs = write(out, manifest.max_seq().unwrap_or(0) + 1, || {
                    if let Some(e) = held.take() { return Ok(Some(e)); }
                    while let Some((mut r, _)) = walk.next_record()? {
                        n += 1;
                        if made >= want * 2 { return Ok(None); }
                        if n % stride == 0 { r.title = format!("{} revision{stamp}", r.title); made += 1; return Ok(Some(Entry::Live(r))); }
                        if n % stride == 1 { made += 1; return Ok(Some(Entry::Live(r))); }
                    }
                    Ok(None)
                })?;
                let mut all = manifest.segments.clone();
                all.extend(segs);
                install(out, Some((&signed, &manifest)), all)
            }
        }
        Some("subset") => {
            // localcat subset SRC OUT IDS_TSV: catalogue records whose identifier a day-sample row names.
            let (src, out) = (Path::new(&a[1]), Path::new(&a[2]));
            let mut want = std::collections::HashSet::new();
            for line in std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::open(&a[3])?)) {
                let line = line?;
                let p: Vec<&str> = line.split('\t').collect();
                if p[5].starts_with("day-") { want.insert(p[0].to_owned()); }
            }
            let key = ChunkId::from_hex(PUBLISHER).context("key")?;
            let state = AppState::open(src, VerifyingKey::from_bytes(&key.0)?, 64)?;
            let snap = state.current();
            let mut walk = Merged::new(&snap)?;
            std::fs::create_dir_all(out)?;
            let segs = write(out, 1, || { while let Some((r, _)) = walk.next_record()? { if want.contains(&r.identifier) { return Ok(Some(Entry::Live(r))); } } Ok(None) })?;
            install(out, None, segs)
        }
        Some("rollup") => {
            let out = Path::new(&a[1]);
            let (signed, manifest) = current(out)?;
            let state = AppState::open(out, test_key(7).verifying_key(), 64)?;
            let snap = state.current();
            let mut walk = Merged::new(&snap)?;
            let segs = write(out, manifest.max_seq().unwrap_or(0) + 1, || Ok(walk.next_record()?.map(|(r, _)| Entry::Live(r))))?;
            install(out, Some((&signed, &manifest)), segs)
        }
        _ => bail!("localcat create|delta|rollup ..."),
    }
}
