// The library has no sequential scan API. Compile its existing private wire
// decoders into this isolated reader, without modifying the workspace crate.
#[allow(dead_code)]
#[path = "../../../../../../crates/index-format/src/enc.rs"]
mod enc;
#[allow(dead_code)]
#[path = "../../../../../../crates/index-format/src/record.rs"]
mod record;
#[allow(dead_code, clippy::collapsible_if)]
#[path = "../../../../../../crates/index-format/src/segment.rs"]
mod segment;
mod chunk {
    pub use index_format::chunk::*;
}
mod error {
    pub use index_format::error::*;
}

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use enc::{Read, Slice};
use index_format::{Manifest, SegmentDesc, SignedManifest, VerifyingKey, verify_chunk};
use record::{Entry, decode_entry};
use segment::Directory;
use serde::Serialize;

// Public verification key from deploy/catalog/catalog.service.
const PUBLISHER: &str = "e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772";

fn open_manifest(path: &Path) -> Result<Manifest> {
    let signed = SignedManifest::from_bytes(fs::read(path)?)?;
    let key = chunk::ChunkId::from_hex(PUBLISHER).context("publisher key")?;
    let manifest = signed.verify(&VerifyingKey::from_bytes(&key.0)?)?;
    eprintln!(
        "verified manifest {} sequence {}, {} segments, {} chunks × {} bytes, {} entries",
        chunk::ChunkId(signed.id()).to_hex(),
        manifest.sequence,
        manifest.segments.len(),
        manifest.chunk_refs().count(),
        manifest.chunk_size,
        manifest
            .segments
            .iter()
            .map(|s| u64::from(s.record_count))
            .sum::<u64>(),
    );
    for (position, seg) in manifest.segments.iter().enumerate() {
        eprintln!(
            "#{position} seq={} entries={} chunks={} range={:?}..={:?}",
            seg.seq,
            seg.record_count,
            seg.chunks.len(),
            seg.min_id,
            seg.max_id
        );
    }
    Ok(manifest)
}

struct SegmentInput<'a> {
    desc: &'a SegmentDesc,
    chunk_size: u32,
    cache: &'a Path,
    current: Option<(usize, Vec<u8>)>,
}

impl<'a> SegmentInput<'a> {
    fn new(desc: &'a SegmentDesc, chunk_size: u32, cache: &'a Path) -> Self {
        Self {
            desc,
            chunk_size,
            cache,
            current: None,
        }
    }

    fn read(&mut self, mut offset: u64, length: u64) -> Result<Vec<u8>> {
        ensure!(
            offset
                .checked_add(length)
                .is_some_and(|end| end <= self.desc.stream_len)
        );
        let mut bytes = Vec::with_capacity(length as usize);
        while bytes.len() < length as usize {
            let chunk_size = u64::from(self.chunk_size);
            let position = (offset / chunk_size) as usize;
            let skip = (offset % chunk_size) as usize;
            if self
                .current
                .as_ref()
                .is_none_or(|(loaded, _)| *loaded != position)
            {
                let reference = &self.desc.chunks[position];
                let path = self.cache.join(reference.root.to_hex());
                let data = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
                verify_chunk(reference, self.chunk_size, &data)
                    .with_context(|| format!("verify {}", path.display()))?;
                self.current = Some((position, data));
            }
            let take = (length as usize - bytes.len()).min(self.chunk_size as usize - skip);
            bytes.extend_from_slice(&self.current.as_ref().unwrap().1[skip..skip + take]);
            offset += take as u64;
        }
        Ok(bytes)
    }

    fn directory(&mut self) -> Result<Directory> {
        let bytes = self.read(self.desc.dir_offset, self.desc.dir_len)?;
        let descriptor = segment::SegmentDesc {
            seq: self.desc.seq,
            min_id: self.desc.min_id.clone(),
            max_id: self.desc.max_id.clone(),
            record_count: self.desc.record_count,
            stream_len: self.desc.stream_len,
            dir_offset: self.desc.dir_offset,
            dir_len: self.desc.dir_len,
            chunks: self.desc.chunks.clone(),
        };
        Ok(Directory::decode(&bytes, &descriptor)?)
    }
}

fn roots(
    needed: &mut BTreeSet<String>,
    descriptor: &SegmentDesc,
    chunk_size: u64,
    offset: u64,
    length: u64,
) {
    let first = (offset / chunk_size) as usize;
    let last = ((offset + length - 1) / chunk_size) as usize;
    needed.extend(
        descriptor.chunks[first..=last]
            .iter()
            .map(|r| r.root.to_hex()),
    );
}

struct Selection {
    whole: bool,
    target: u32,
}

fn select_segments(segments: &[SegmentDesc], target: u64) -> Vec<Selection> {
    // A segment whose range overlaps any earlier range may shadow a sampled
    // earlier record. Take it in full regardless of its size.
    let overlap: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(i, current)| {
            segments[..i]
                .iter()
                .any(|older| current.min_id <= older.max_id && older.min_id <= current.max_id)
        })
        .collect();
    let whole: u64 = segments
        .iter()
        .zip(&overlap)
        .filter(|(_, overlaps)| **overlaps)
        .map(|(desc, _)| u64::from(desc.record_count))
        .sum();
    let disjoint: u64 = segments
        .iter()
        .zip(&overlap)
        .filter(|(_, overlaps)| !**overlaps)
        .map(|(desc, _)| u64::from(desc.record_count))
        .sum();
    let fractional_target = target.saturating_sub(whole).min(disjoint);
    segments
        .iter()
        .zip(overlap)
        .map(|(desc, whole)| Selection {
            whole,
            target: if whole {
                desc.record_count
            } else {
                (fractional_target * u64::from(desc.record_count)).div_ceil(disjoint.max(1)) as u32
            },
        })
        .collect()
}

fn selected_blocks(dir: &Directory, selection: &Selection) -> Vec<usize> {
    if selection.whole {
        return (0..dir.rec.len()).collect();
    }
    if selection.target == 0 {
        return vec![];
    }
    let mut selected = BTreeSet::new();
    // Approximately 1,500 entries per block. Select entire record blocks
    // near evenly spaced ordinal midpoints within each segment.
    let desired = (u64::from(selection.target) * dir.rec.len() as u64)
        .div_ceil(u64::from(dir.record_count))
        .min(dir.rec.len() as u64);
    for i in 0..desired {
        let midpoint = ((2 * i + 1) * u64::from(dir.record_count) / (2 * desired)) as u32;
        let block = dir.rec.partition_point(|fence| fence.first_ord <= midpoint) - 1;
        selected.insert(block);
    }
    selected.into_iter().collect()
}

#[derive(Serialize)]
struct Row<'a> {
    identifier: &'a str,
    title: &'a str,
    mediatype: &'a str,
    collection: &'a [String],
    item_size: u64,
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args
        .next()
        .context("catalogue <directories|chunks|extract> WORK [TARGET]")?;
    let work = PathBuf::from(args.next().context("work directory")?);
    let target: u64 = args.next().map_or(Ok(11_000_000), |arg| arg.parse())?;
    let manifest = open_manifest(&work.join("manifest.ixsm"))?;
    let cache = work.join("chunks");
    let chunk_size = u64::from(manifest.chunk_size);
    let mut required = BTreeSet::new();
    let plans = select_segments(&manifest.segments, target);
    let mut shadowed = HashSet::new();
    let mut visible_total = 0;
    for (desc, selection) in manifest.segments.iter().zip(plans.iter()).rev() {
        if mode == "directories" {
            roots(
                &mut required,
                desc,
                chunk_size,
                desc.dir_offset,
                desc.dir_len,
            );
            continue;
        }
        let mut input = SegmentInput::new(desc, manifest.chunk_size, &cache);
        let dir = input.directory()?;
        let selected = selected_blocks(&dir, selection);
        if mode == "chunks" {
            for &i in &selected {
                let block = &dir.rec[i];
                roots(&mut required, desc, chunk_size, block.off, block.len);
            }
            continue;
        }
        ensure!(mode == "extract");
        let mut out = BufWriter::new(File::create(work.join(format!("s{}.jsonl", desc.seq)))?);
        let mut count = 0;
        let mut tombstones = 0;
        let mut hidden = 0;
        for i in selected {
            let fence = &dir.rec[i];
            let bytes = input.read(fence.off, fence.len)?;
            let mut wire = Slice::new(&bytes);
            ensure!(wire.u8()? == 0, "unsupported record block codec");
            let entries = wire.u32le()?;
            let end = dir
                .rec
                .get(i + 1)
                .map_or(dir.record_count, |next| next.first_ord);
            ensure!(entries == end - fence.first_ord, "wrong block length");
            for ordinal in 0..entries {
                let entry = decode_entry(&mut wire)?;
                if ordinal == 0 {
                    ensure!(fence.first == entry.identifier());
                }
                let already_seen = shadowed.contains(entry.identifier());
                if selection.whole {
                    shadowed.insert(entry.identifier().to_owned());
                }
                match entry {
                    Entry::Live(record) if !already_seen => {
                        serde_json::to_writer(
                            &mut out,
                            &Row {
                                identifier: &record.identifier,
                                title: &record.title,
                                mediatype: &record.mediatype,
                                collection: &record.collections,
                                item_size: record.size,
                            },
                        )?;
                        out.write_all(b"\n")?;
                        count += 1;
                    }
                    Entry::Live(_) => hidden += 1,
                    Entry::Tombstone(_) => tombstones += 1,
                }
            }
            wire.done()?;
        }
        out.flush()?;
        visible_total += count;
        eprintln!(
            "seq={} full={} visible={count} hidden={hidden} tombstones={tombstones}",
            desc.seq, selection.whole
        );
    }
    match mode.as_str() {
        "directories" | "chunks" => {
            for id in required {
                println!("{id}");
            }
        }
        "extract" => eprintln!("visible_total={visible_total}"),
        _ => bail!("unknown mode {mode}"),
    }
    Ok(())
}
