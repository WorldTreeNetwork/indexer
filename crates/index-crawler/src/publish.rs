//! Pack emission, the shrink guard, manifest install, and delta rollup.
//!
//! The publisher lock is held only inside this module, and only from the
//! start of a pack write through `install`. Fetch and sort never call it.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use index_format::{
    compact, BuildConfig, ChunkId, ChunkRef, ChunkSink, ChunkSource, Index, Manifest,
    SegmentBuilder, SegmentDesc, SignedManifest, SigningKey, VerifyingKey,
};
use index_server::store::{self, Publisher};

use crate::options::Mode;
use crate::records::{hex_decode_fixed, hex_encode, StoredRecord};
use crate::sort::Merge;
use crate::state::{self, ChunkFile, Emit, SegFile, SortPlan};

/// `true` when `new` is below `pct` percent of `old`. Zero `old` is never below.
pub fn below_min(old: u64, new: u64, pct: u32) -> bool {
    old > 0 && u128::from(new) * 100 < u128::from(old) * u128::from(pct)
}

pub fn public_hex(key: &SigningKey) -> String {
    hex_encode(&key.verifying_key().to_bytes())
}

pub fn manifest_record_count(manifest: &Manifest) -> u64 {
    manifest
        .segments
        .iter()
        .map(|s| u64::from(s.record_count))
        .sum()
}

pub fn count_sorted(state_dir: &Path, plan: &SortPlan) -> Result<(u64, u64)> {
    let mut merge = Merge::open(state_dir, plan)?;
    let mut records = 0u64;
    let mut max_updated = 0u64;
    while let Some(rec) = merge.pop()? {
        records += 1;
        max_updated = max_updated.max(rec.updated_unix);
    }
    Ok((records, max_updated))
}

struct DiscardSink;

impl ChunkSink for DiscardSink {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> index_format::Result<()> {
        if ChunkRef::of(&bytes) != *r {
            return Err(index_format::Error::Sink(
                "rebuilt chunk ref mismatch".into(),
            ));
        }
        Ok(())
    }
}

struct FileSink {
    file: std::io::BufWriter<File>,
}

impl ChunkSink for FileSink {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> index_format::Result<()> {
        if ChunkRef::of(&bytes) != *r {
            return Err(index_format::Error::Sink(
                "rollup chunk ref mismatch".into(),
            ));
        }
        self.file
            .write_all(&bytes)
            .map_err(|e| index_format::Error::Sink(e.to_string()))
    }
}

struct Feed {
    merge: Merge,
    pending: Option<StoredRecord>,
    last_id: Option<String>,
}

impl Feed {
    fn open(state_dir: &Path, plan: &SortPlan) -> Result<Self> {
        Ok(Self {
            merge: Merge::open(state_dir, plan)?,
            pending: None,
            last_id: None,
        })
    }

    fn pull(&mut self) -> Result<Option<StoredRecord>> {
        if let Some(rec) = self.pending.take() {
            return Ok(Some(rec));
        }
        self.merge.pop()
    }

    fn peek(&mut self) -> Result<bool> {
        if self.pending.is_some() {
            return Ok(true);
        }
        self.pending = self.pull()?;
        Ok(self.pending.is_some())
    }

    fn take_checked(&mut self) -> Result<Option<StoredRecord>> {
        let Some(rec) = self.pull()? else {
            return Ok(None);
        };
        if let Some(prev) = &self.last_id {
            if rec.identifier.as_bytes() <= prev.as_bytes() {
                bail!(
                    "spooled records are not strictly ascending at {}",
                    rec.identifier
                );
            }
        }
        self.last_id = Some(rec.identifier.clone());
        Ok(Some(rec))
    }

    fn skip(&mut self, n: u64) -> Result<()> {
        let mut left = n;
        while left > 0 {
            if self.take_checked()?.is_none() {
                bail!("emit checkpoint is past the end of the sorted records");
            }
            left -= 1;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub fn emit_and_install(
    data: &Path,
    state_dir: &Path,
    mode: Mode,
    cfg: BuildConfig,
    created_unix: u64,
    expected: u64,
    key: &SigningKey,
    installed: &Option<(SignedManifest, Manifest)>,
    plan: &SortPlan,
    on_locked: &mut Option<Box<dyn FnMut() + Send>>,
    stop_after_segments: Option<u32>,
) -> Result<Vec<SegmentDesc>> {
    let mut emit = if let Some(existing) = state::load_emit(state_dir)? {
        existing
    } else {
        let manifest = installed.as_ref().map(|(_, m)| m);
        let fresh = Emit {
            consumed: 0,
            next_seq: high_water(data, manifest) + 1,
            created_unix,
            segments: Vec::new(),
        };
        state::save_emit(state_dir, &fresh)?;
        fresh
    };
    let mut feed = Feed::open(state_dir, plan)?;
    feed.skip(emit.consumed)?;
    let publisher = Publisher::open(data).context("opening the publisher")?;
    if let Some(hook) = on_locked.as_mut() {
        hook();
    }
    let mut committed_now = 0u32;
    loop {
        if !feed.peek()? {
            break;
        }
        let seq = emit.next_seq;
        let desc = if store::pack_path(data, seq).exists() {
            rebuild_and_check(cfg, seq, data, &mut feed)?
        } else {
            write_pack(&publisher, cfg, seq, data, &mut feed)?
        };
        committed_now += 1;
        // A stop here is the crash window after commit and before the
        // checkpoint: the pack is on disk, emit.json still names this seq.
        if stop_after_segments == Some(committed_now) {
            bail!("stopped after {committed_now} segment(s)");
        }
        emit.consumed += u64::from(desc.record_count);
        emit.next_seq = seq + 1;
        emit.segments.push(seg_to_file(&desc));
        state::save_emit(state_dir, &emit)?;
    }
    if emit.consumed != expected {
        bail!(
            "emitted {} records but the sorted pages hold {expected}",
            emit.consumed
        );
    }
    let fresh_segs = segs_from_files(&emit.segments)?;
    let segments = match mode {
        Mode::Full => fresh_segs,
        Mode::Refresh => {
            let mut all = installed
                .as_ref()
                .map(|(_, m)| m.segments.clone())
                .unwrap_or_default();
            all.extend(fresh_segs);
            all
        }
        Mode::Rollup => bail!("internal: rollup does not emit a crawl"),
    };
    let signed = sign_manifest(
        installed,
        segments.clone(),
        emit.created_unix,
        cfg.chunk_size,
        key,
    )?;
    publisher
        .install(&signed, &key.verifying_key())
        .context("installing the manifest")?;
    Ok(segments)
}

fn rebuild_and_check(
    cfg: BuildConfig,
    seq: u64,
    data: &Path,
    feed: &mut Feed,
) -> Result<SegmentDesc> {
    let mut sink = DiscardSink;
    let desc = {
        let mut builder =
            SegmentBuilder::new(cfg, seq, &mut sink).map_err(|e| anyhow!("segment {seq}: {e}"))?;
        push_until_full(&mut builder, feed)?;
        builder
            .finish()
            .map_err(|e| anyhow!("segment {seq}: {e}"))?
    };
    let desc = desc.ok_or_else(|| {
        anyhow!("segment {seq}: published pack exists but the rebuilt segment is empty")
    })?;
    verify_pack(data, &desc, cfg.chunk_size)?;
    Ok(desc)
}

fn write_pack(
    publisher: &Publisher,
    cfg: BuildConfig,
    seq: u64,
    data: &Path,
    feed: &mut Feed,
) -> Result<SegmentDesc> {
    let tmp = store::segments_dir(data).join(format!(".s{seq:020}.seg.tmp"));
    if tmp.exists() {
        fs::remove_file(&tmp)
            .with_context(|| format!("removing crashed pack tmp {}", tmp.display()))?;
    }
    let mut writer = publisher
        .pack_writer(seq)
        .with_context(|| format!("opening pack writer for segment {seq}"))?;
    let desc = {
        let mut builder = SegmentBuilder::new(cfg, seq, &mut writer)
            .map_err(|e| anyhow!("segment {seq}: {e}"))?;
        push_until_full(&mut builder, feed)?;
        builder
            .finish()
            .map_err(|e| anyhow!("segment {seq}: {e}"))?
    };
    let desc = desc.ok_or_else(|| anyhow!("segment {seq}: internal empty segment"))?;
    writer
        .commit(&desc)
        .with_context(|| format!("committing segment {seq}"))?;
    Ok(desc)
}

fn push_until_full(
    builder: &mut SegmentBuilder<'_, impl ChunkSink + ?Sized>,
    feed: &mut Feed,
) -> Result<()> {
    while !builder.is_full() {
        let Some(rec) = feed.take_checked()? else {
            break;
        };
        builder
            .push(rec.entry())
            .map_err(|e| anyhow!("pushing {}: {e}", rec.identifier))?;
    }
    Ok(())
}

fn verify_pack(data: &Path, desc: &SegmentDesc, chunk_size: u32) -> Result<()> {
    let path = store::pack_path(data, desc.seq);
    let mut file = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    let want = desc.chunks.len() as u64 * u64::from(chunk_size);
    let have = file.metadata().map(|m| m.len()).unwrap_or(0);
    if have != want {
        bail!(
            "segment {}: {} is {have} bytes, rebuilt segment needs {want}",
            desc.seq,
            path.display()
        );
    }
    let mut buf = vec![0u8; chunk_size as usize];
    for (i, expected) in desc.chunks.iter().enumerate() {
        file.read_exact(&mut buf)
            .with_context(|| format!("reading chunk {i} of segment {}", desc.seq))?;
        if ChunkRef::of(&buf) != *expected {
            bail!(
                "segment {}: pack bytes differ from the rebuilt segment at chunk {i}",
                desc.seq
            );
        }
    }
    Ok(())
}

fn sign_manifest(
    installed: &Option<(SignedManifest, Manifest)>,
    segments: Vec<SegmentDesc>,
    created_unix: u64,
    chunk_size: u32,
    key: &SigningKey,
) -> Result<SignedManifest> {
    let manifest = if let Some((signed, current)) = installed {
        if current.chunk_size != chunk_size {
            bail!(
                "chunk size {chunk_size} does not match the installed manifest ({})",
                current.chunk_size
            );
        }
        current.successor(signed.id(), segments, created_unix)
    } else {
        let mut genesis =
            Manifest::genesis(key.verifying_key().to_bytes(), chunk_size, created_unix);
        genesis.sequence = 1;
        genesis.segments = segments;
        genesis
    };
    manifest
        .sign(key)
        .map_err(|e| anyhow!("signing the manifest: {e}"))
}

pub fn high_water(data: &Path, manifest: Option<&Manifest>) -> u64 {
    let mut hw = 0u64;
    if let Some(manifest) = manifest {
        for seg in &manifest.segments {
            hw = hw.max(seg.seq);
        }
    }
    if let Ok(rd) = fs::read_dir(store::segments_dir(data)) {
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy();
            if let Some(seq) = parse_pack_name(&name) {
                hw = hw.max(seq);
            }
        }
    }
    hw
}

fn parse_pack_name(name: &str) -> Option<u64> {
    let rest = name.strip_prefix('s')?.strip_suffix(".seg")?;
    if rest.len() != 20 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn seg_to_file(seg: &SegmentDesc) -> SegFile {
    SegFile {
        seq: seg.seq,
        min_id: seg.min_id.clone(),
        max_id: seg.max_id.clone(),
        record_count: seg.record_count,
        stream_len: seg.stream_len,
        dir_offset: seg.dir_offset,
        dir_len: seg.dir_len,
        chunks: seg
            .chunks
            .iter()
            .map(|c| ChunkFile {
                root: c.root.to_hex(),
                sha1: hex_encode(&c.sha1),
            })
            .collect(),
    }
}

fn segs_from_files(files: &[SegFile]) -> Result<Vec<SegmentDesc>> {
    files.iter().map(seg_from_file).collect()
}

fn seg_from_file(file: &SegFile) -> Result<SegmentDesc> {
    let mut chunks = Vec::with_capacity(file.chunks.len());
    for chunk in &file.chunks {
        let root = ChunkId::from_hex(&chunk.root).context("bad chunk root in emit checkpoint")?;
        let sha =
            hex_decode_fixed::<20>(&chunk.sha1).context("bad chunk sha1 in emit checkpoint")?;
        chunks.push(ChunkRef { root, sha1: sha });
    }
    Ok(SegmentDesc {
        seq: file.seq,
        min_id: file.min_id.clone(),
        max_id: file.max_id.clone(),
        record_count: file.record_count,
        stream_len: file.stream_len,
        dir_offset: file.dir_offset,
        dir_len: file.dir_len,
        chunks,
    })
}

/// Compact the delta suffix. Returns whether a manifest was installed.
pub fn rollup(
    data: &Path,
    state_dir: &Path,
    key: &SigningKey,
    cfg: BuildConfig,
    base_segments: u32,
    on_locked: &mut Option<Box<dyn FnMut() + Send>>,
    created_unix: u64,
) -> Result<bool> {
    let publisher = Publisher::open(data).context("opening the publisher for rollup")?;
    if let Some(hook) = on_locked.as_mut() {
        hook();
    }
    let (signed, manifest) = match store::read_manifest(data, &key.verifying_key()) {
        Ok(pair) => pair,
        Err(e) => {
            if !store::manifest_path(data).exists() {
                bail!("rollup requires an installed manifest");
            }
            return Err(e).context("reading the installed manifest");
        }
    };
    if manifest.chunk_size != cfg.chunk_size {
        bail!("chunk size does not match the installed manifest");
    }
    let base = base_segments as usize;
    if manifest.segments.len() <= base {
        return Ok(false);
    }
    if base == 0 {
        bail!("rollup refuses to compact from the oldest segment");
    }
    let source = PackSource::open(data, &manifest)?;
    let index = Index::open(manifest.clone(), source);
    let first_seq = high_water(data, Some(&manifest)) + 1;
    let tmp_path = state::rollup_tmp(state_dir);
    if tmp_path.exists() {
        fs::remove_file(&tmp_path).with_context(|| format!("removing {}", tmp_path.display()))?;
    }
    let descs = {
        let file =
            File::create(&tmp_path).with_context(|| format!("creating {}", tmp_path.display()))?;
        let mut sink = FileSink {
            file: std::io::BufWriter::new(file),
        };
        let range = base..manifest.segments.len();
        let descs = compact(&index, range, cfg, first_seq, &mut sink)
            .map_err(|e| anyhow!("rollup: {e}"))?;
        sink.file.flush().context("flushing rollup output")?;
        sink.file
            .get_ref()
            .sync_all()
            .context("syncing rollup output")?;
        descs
    };
    if descs.is_empty() {
        bail!("rollup produced no segments");
    }
    let mut input =
        File::open(&tmp_path).with_context(|| format!("reading {}", tmp_path.display()))?;
    for desc in &descs {
        let tmp = store::segments_dir(data).join(format!(".s{:020}.seg.tmp", desc.seq));
        if tmp.exists() {
            fs::remove_file(&tmp).with_context(|| format!("removing {}", tmp.display()))?;
        }
        let mut writer = publisher.pack_writer(desc.seq)?;
        let mut buf = vec![0u8; cfg.chunk_size as usize];
        for (i, expected) in desc.chunks.iter().enumerate() {
            input
                .read_exact(&mut buf)
                .with_context(|| format!("reading rollup chunk {i} of segment {}", desc.seq))?;
            let got = ChunkRef::of(&buf);
            if got != *expected {
                bail!(
                    "rollup segment {} chunk {i} does not match the descriptor",
                    desc.seq
                );
            }
            ChunkSink::put(&mut writer, &got, buf.clone())
                .map_err(|e| anyhow!("writing rollup chunk: {e}"))?;
        }
        writer.commit(desc)?;
    }
    let mut segments = manifest.segments[..base].to_vec();
    segments.extend(descs);
    let signed = sign_manifest(
        &Some((signed, manifest)),
        segments,
        created_unix,
        cfg.chunk_size,
        key,
    )?;
    publisher
        .install(&signed, &key.verifying_key())
        .context("installing the rolled-up manifest")?;
    let _ = fs::remove_file(&tmp_path);
    Ok(true)
}

pub fn lookup(data: &Path, key: &VerifyingKey, id: &str) -> Result<Option<index_format::Record>> {
    let (_signed, manifest) = store::read_manifest(data, key)?;
    let source = PackSource::open(data, &manifest)?;
    let index = Index::open(manifest, source);
    index.get(id).map_err(|e| anyhow!("{e}"))
}

struct PackSource {
    chunk_size: u32,
    locs: std::collections::HashMap<ChunkId, (std::path::PathBuf, usize)>,
}

impl PackSource {
    fn open(data: &Path, manifest: &Manifest) -> Result<Self> {
        let mut locs = std::collections::HashMap::new();
        for seg in &manifest.segments {
            let path = store::pack_path(data, seg.seq);
            for (i, chunk) in seg.chunks.iter().enumerate() {
                locs.entry(chunk.root).or_insert((path.clone(), i));
            }
        }
        Ok(Self {
            chunk_size: manifest.chunk_size,
            locs,
        })
    }
}

impl ChunkSource for PackSource {
    fn chunk(&self, id: &ChunkId) -> index_format::Result<Arc<[u8]>> {
        let Some((path, index)) = self.locs.get(id) else {
            return Err(index_format::Error::MissingChunk(*id));
        };
        let mut file = File::open(path).map_err(|e| index_format::Error::Io(e.to_string()))?;
        let cs = self.chunk_size as u64;
        file.seek(SeekFrom::Start(*index as u64 * cs))
            .map_err(|e| index_format::Error::Io(e.to_string()))?;
        let mut buf = vec![0u8; self.chunk_size as usize];
        file.read_exact(&mut buf)
            .map_err(|e| index_format::Error::Io(e.to_string()))?;
        Ok(Arc::from(buf))
    }
}
