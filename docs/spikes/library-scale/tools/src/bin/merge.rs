//! Merge the crawler's per-day library snapshots into one snapshot with the production writer.
//! merge SWEEPS OUT SUFFIX(-short|-prose) GENERATION LINEAGE
use anyhow::{Context, Result};
use library_format::{Counters, Head, Reader, Row, SnapshotWriter, VERSION};
use std::{cmp::Reverse, collections::BinaryHeap, path::PathBuf};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (sweeps, out, suffix) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]), &a[2]);
    let generation: u64 = a[3].parse()?;
    let mut readers = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(&sweeps)?.filter_map(|e| e.ok()).map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("day-") && n.ends_with(suffix.as_str()) }) && p.join("library.json").exists()).collect();
    dirs.sort();
    let mut heap: BinaryHeap<Reverse<(String, usize)>> = BinaryHeap::new();
    let mut heads: Vec<Option<Row>> = Vec::new();
    for dir in dirs {
        let mut r = Reader::open(&dir)?;
        let row = r.next_row()?;
        if let Some(row) = &row { heap.push(Reverse((row.identifier.clone(), readers.len()))); }
        heads.push(row); readers.push(r);
    }
    std::fs::create_dir_all(out.join("snapshots"))?;
    let sweep = format!("{:032x}", 0xabcdu128 + u128::from(generation));
    let mut w = SnapshotWriter::compressed(std::fs::File::create(out.join("snapshots").join(format!("{sweep}.jsonl.zst")))?)?;
    let mut counters = Counters::default();
    let mut last = String::new();
    while let Some(Reverse((id, i))) = heap.pop() {
        let row = heads[i].take().context("head")?;
        if id != last { counters.observe(&row); w.push(&row)?; last = id; }
        heads[i] = readers[i].next_row()?;
        if let Some(n) = &heads[i] { heap.push(Reverse((n.identifier.clone(), i))); }
    }
    let (rows, bytes, sha256) = w.finish()?;
    let projection = suffix.trim_start_matches('-').to_owned();
    let head = Head { version: VERSION, lineage: a[4].clone(), sweep: sweep.clone(), generation, query: "*:*".into(), projection, file: format!("{sweep}.jsonl.zst"), rows, bytes, sha256, counters };
    std::fs::write(out.join("library.json"), serde_json::to_vec(&head)?)?;
    println!("{}", serde_json::to_string(&head)?);
    Ok(())
}
