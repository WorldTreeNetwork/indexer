//! Build a seeded data directory through `Publisher`.

use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
use index_format::{
    BuildConfig, Entry, Manifest, SegmentBuilder, SegmentDesc, SignedManifest, SigningKey,
    VerifyingKey, DEFAULT_CHUNK_SIZE,
};
use index_server::store::Publisher;

use crate::catalog::{self, TitleKind};
use crate::cli::Args;
use crate::plan;

pub struct Catalog {
    pub records: u64,
    pub delta_records: u64,
    pub successor_records: u64,
    pub segment_entries: u64,
    pub base_segments: u32,
    pub chunk_size: u32,
    pub chunks: Vec<String>,
    pub pack_bytes: u64,
    pub stored_entries: u64,
    pub sequence: u64,
    pub successor_sequence: u64,
    pub key_hex: String,
    pub title_bytes: usize,
    pub seed: u64,
    pub successor: SignedManifest,
}

pub fn verifying_key() -> VerifyingKey {
    SigningKey::from_bytes(&[plan::TEST_KEY_BYTE; 32]).verifying_key()
}

pub fn build(args: &Args) -> Result<Catalog> {
    check_shape(args)?;
    reset_dir(&args.data)?;
    let key = SigningKey::from_bytes(&[plan::TEST_KEY_BYTE; 32]);
    let verifying = key.verifying_key();
    let publisher_bytes = verifying.to_bytes();
    let publisher = Publisher::open(&args.data)?;
    let mut manifest = Manifest::genesis(publisher_bytes, DEFAULT_CHUNK_SIZE, plan::CREATED_UNIX);
    let mut signed = manifest.sign(&key)?;
    let mut segments: Vec<SegmentDesc> = Vec::new();
    let mut chunks = Vec::new();
    let mut seq = 1u64;
    let mut base_segments = 0u32;

    let started = Instant::now();
    let mut cursor = 0u64;
    while cursor < args.records {
        let end = (cursor + args.segment_entries).min(args.records);
        let desc = write_segment(
            &publisher,
            seq,
            args.segment_entries,
            (cursor..end).map(|i| Entry::Live(catalog::record(i, TitleKind::Base))),
        )?;
        chunks.extend(desc.chunks.iter().map(|c| c.root.to_hex()));
        eprintln!(
            "index-load: base segment {seq} records {}..{end} chunks {}",
            cursor,
            desc.chunks.len()
        );
        segments.push(desc);
        base_segments += 1;
        seq += 1;
        cursor = end;
    }
    install_next(
        &publisher,
        &key,
        &verifying,
        &mut manifest,
        &mut signed,
        segments.clone(),
        plan::CREATED_UNIX + 1,
    )?;

    if args.delta_records > 0 {
        let desc = write_ids(
            &publisher,
            seq,
            args.segment_entries,
            0,
            args.delta_records,
            TitleKind::Delta1,
        )?;
        chunks.extend(desc.chunks.iter().map(|c| c.root.to_hex()));
        eprintln!(
            "index-load: delta segment {seq} records {} chunks {}",
            args.delta_records,
            desc.chunks.len()
        );
        segments.push(desc);
        seq += 1;
        install_next(
            &publisher,
            &key,
            &verifying,
            &mut manifest,
            &mut signed,
            segments.clone(),
            plan::CREATED_UNIX + 2,
        )?;
    }
    let sequence = manifest.sequence;

    let successor_sequence = sequence + 1;
    let desc = write_ids(
        &publisher,
        seq,
        args.segment_entries,
        1,
        args.successor_records,
        TitleKind::Delta2,
    )?;
    eprintln!(
        "index-load: successor segment {seq} packed (not installed) records {} chunks {}",
        args.successor_records,
        desc.chunks.len()
    );
    segments.push(desc);
    let next = manifest.successor(signed.id(), segments, plan::CREATED_UNIX + 3);
    let successor = next.sign(&key)?;
    drop(publisher);

    let pack_bytes = installed_pack_bytes(
        &args.data,
        sequence_pack_count(base_segments, args.delta_records),
    )?;
    let stored_entries = args.records + args.delta_records;
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "index-load: generated {stored_entries} entries in {secs:.1}s, {:.1} B/entry stored, sequence {sequence}",
        pack_bytes as f64 / stored_entries as f64
    );
    Ok(Catalog {
        records: args.records,
        delta_records: args.delta_records,
        successor_records: args.successor_records,
        segment_entries: args.segment_entries,
        base_segments,
        chunk_size: DEFAULT_CHUNK_SIZE,
        chunks,
        pack_bytes,
        stored_entries,
        sequence,
        successor_sequence,
        key_hex: catalog::hex(&publisher_bytes),
        title_bytes: catalog::title(0, TitleKind::Base).len(),
        seed: args.seed,
        successor,
    })
}

fn sequence_pack_count(base_segments: u32, delta_records: u64) -> u64 {
    u64::from(base_segments) + u64::from(delta_records > 0)
}

fn check_shape(args: &Args) -> Result<()> {
    if args.records == 0 || args.segment_entries == 0 {
        bail!("records and segment-entries must be at least 1");
    }
    if args.records >= 10_000_000_000 {
        bail!("identifiers are 10 digits; refuse records >= 10000000000");
    }
    if args.segment_entries > u64::from(u32::MAX) {
        bail!("segment-entries must fit in u32");
    }
    if args.window_secs == 0 {
        bail!("window-secs must be at least 1");
    }
    if args.successor_records == 0 {
        bail!("successor-records must be at least 1 so the mixed scenario can publish one");
    }
    if args.delta_records > args.segment_entries || args.successor_records > args.segment_entries {
        bail!("delta and successor must each fit in one segment");
    }
    fit("delta", args.records, 0, args.delta_records)?;
    fit("successor", args.records, 1, args.successor_records)?;
    if args.records < plan::HOT_ANNOUNCE {
        bail!(
            "records must be at least {} so the announce set exists",
            plan::HOT_ANNOUNCE
        );
    }
    Ok(())
}

fn fit(name: &str, records: u64, start: u64, count: u64) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let last = start + (count - 1) * plan::STRIDE;
    if last >= records {
        bail!(
            "{name} last index {last} is past records {records} at stride {}",
            plan::STRIDE
        );
    }
    Ok(())
}

fn reset_dir(path: &Path) -> Result<()> {
    if path.components().count() < 2 {
        bail!("refusing to replace {}", path.display());
    }
    if path.exists() {
        fs::remove_dir_all(path).with_context(|| format!("removing {}", path.display()))?;
    }
    fs::create_dir_all(path)?;
    Ok(())
}

fn write_ids(
    publisher: &Publisher,
    seq: u64,
    max_entries: u64,
    start: u64,
    count: u64,
    kind: TitleKind,
) -> Result<SegmentDesc> {
    let indexes = (0..count).map(move |k| start + k * plan::STRIDE);
    write_segment(
        publisher,
        seq,
        max_entries,
        indexes.map(|i| Entry::Live(catalog::record(i, kind))),
    )
}

fn write_segment(
    publisher: &Publisher,
    seq: u64,
    max_entries: u64,
    entries: impl Iterator<Item = Entry>,
) -> Result<SegmentDesc> {
    let mut writer = publisher.pack_writer(seq)?;
    let cfg = BuildConfig {
        chunk_size: DEFAULT_CHUNK_SIZE,
        max_entries: u32::try_from(max_entries).map_err(|_| anyhow!("segment cap"))?,
    };
    let desc = {
        let mut builder = SegmentBuilder::new(cfg, seq, &mut writer)?;
        let mut n = 0u64;
        for entry in entries {
            builder.push(entry)?;
            n += 1;
            if n.is_multiple_of(100_000) {
                eprintln!("index-load: segment {seq} pushed {n}");
            }
        }
        builder.finish()?.context("empty segment")?
    };
    writer.commit(&desc)?;
    Ok(desc)
}

fn install_next(
    publisher: &Publisher,
    key: &SigningKey,
    verifying: &VerifyingKey,
    manifest: &mut Manifest,
    signed: &mut SignedManifest,
    segments: Vec<SegmentDesc>,
    created: u64,
) -> Result<()> {
    let next = manifest.successor(signed.id(), segments, created);
    let next_signed = next.sign(key)?;
    publisher.install(&next_signed, verifying)?;
    *manifest = next;
    *signed = next_signed;
    Ok(())
}

fn installed_pack_bytes(data: &Path, packs: u64) -> Result<u64> {
    let mut total = 0u64;
    for seq in 1..=packs {
        let path = data.join("segments").join(format!("s{seq:020}.seg"));
        let len = fs::metadata(&path)
            .with_context(|| format!("sizing {}", path.display()))?
            .len();
        total += len;
    }
    Ok(total)
}
