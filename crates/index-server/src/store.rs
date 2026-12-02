//! The data directory: the current signed manifest plus one pack file per
//! segment. Ingest writes it (through [`PackWriter`] or [`import`]); the
//! server maps it. All writes go through [`Publisher`].
//!
//! ```text
//! <data>/manifest.ixsm             current signed manifest
//! <data>/segments/s{seq:020}.seg   chunk i = bytes [i*cs, (i+1)*cs)
//! ```

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering, Ordering as AtomicOrdering};

use anyhow::{anyhow, bail, Context, Result};
use bytes::Bytes;
use index_format::{
    verify_chunk, ChunkRef, ChunkSink, ChunkSource, Manifest, SegmentDesc, SignedManifest,
    VerifyingKey,
};
use memmap2::{Advice, Mmap};
use std::sync::Arc;

/// File name of the current signed manifest inside the data directory.
pub const MANIFEST_FILE: &str = "manifest.ixsm";
/// Directory of segment packs inside the data directory.
pub const SEGMENTS_DIR: &str = "segments";
/// Publisher lock file inside the data directory (advisory; content unused).
pub const LOCK_FILE: &str = ".publish.lock";

pub fn manifest_path(data: &Path) -> PathBuf {
    data.join(MANIFEST_FILE)
}

pub fn segments_dir(data: &Path) -> PathBuf {
    data.join(SEGMENTS_DIR)
}

/// `segments/s{seq:020}.seg`, mirroring the torrent path `s{seq:020}/c{index:010}`.
pub fn pack_path(data: &Path, seq: u64) -> PathBuf {
    segments_dir(data).join(format!("s{seq:020}.seg"))
}

fn tmp_path(data: &Path, seq: u64) -> PathBuf {
    segments_dir(data).join(format!(".s{seq:020}.seg.tmp"))
}

fn sync_dir(dir: &Path) {
    // Best effort: directory fsync is not supported everywhere.
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Read `manifest.ixsm` and verify it with the trusted key.
pub fn read_manifest(data: &Path, key: &VerifyingKey) -> Result<(SignedManifest, Manifest)> {
    let p = manifest_path(data);
    let bytes = fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
    let signed = SignedManifest::from_bytes(bytes).map_err(|e| anyhow!("{}: {e}", p.display()))?;
    let m = signed
        .verify(key)
        .map_err(|e| anyhow!("{}: {e}", p.display()))?;
    Ok((signed, m))
}

/// The single write path into a data directory. Holds an exclusive OS
/// advisory lock on `<data>/.publish.lock` for its whole life (steer.md
/// DECISION 2); the OS releases it when the process exits, so a lock file left
/// by a crashed publisher never blocks the next one. The server never locks.
pub struct Publisher {
    data: PathBuf,
    _lock: File,
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl Publisher {
    fn lock_file(data: &Path) -> Result<File> {
        fs::create_dir_all(data)?;
        let p = data.join(LOCK_FILE);
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .with_context(|| format!("opening {}", p.display()))
    }

    /// Take the publisher lock, waiting for any other holder.
    pub fn open(data: &Path) -> Result<Publisher> {
        let f = Self::lock_file(data)?;
        f.lock().context("taking the publisher lock")?;
        Ok(Publisher {
            data: data.to_path_buf(),
            _lock: f,
        })
    }

    /// Take the publisher lock if it is free; `None` if another publisher holds it.
    pub fn try_open(data: &Path) -> Result<Option<Publisher>> {
        let f = Self::lock_file(data)?;
        match f.try_lock() {
            Ok(()) => Ok(Some(Publisher {
                data: data.to_path_buf(),
                _lock: f,
            })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e).context("taking the publisher lock"),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    /// Writer for segment `seq`'s pack. Exclusive per seq; fails if the pack is
    /// already published or a tmp for it exists.
    pub fn pack_writer(&self, seq: u64) -> Result<PackWriter<'_>> {
        PackWriter::create(self, seq)
    }

    /// Install `signed` as the current manifest: it must verify with `key`, be
    /// newer than the installed manifest (or be the same id), and every pack it
    /// lists must exist with exact length. Written through a unique create-new
    /// temporary file (removed on error), fsynced, renamed into place.
    pub fn install(&self, signed: &SignedManifest, key: &VerifyingKey) -> Result<()> {
        let m = signed.verify(key).map_err(|e| anyhow!("manifest: {e}"))?;
        self.check_fresh(signed, &m, key)?;
        for seg in &m.segments {
            let p = pack_path(&self.data, seg.seq);
            let want = seg.chunks.len() as u64 * m.chunk_size as u64;
            match fs::metadata(&p) {
                Ok(md) if md.len() == want => {}
                Ok(md) => bail!(
                    "segment {}: {} is {} bytes, manifest needs {want}",
                    seg.seq,
                    p.display(),
                    md.len()
                ),
                Err(_) => bail!("segment {}: pack {} is missing", seg.seq, p.display()),
            }
        }
        let n = TMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let tmp = self
            .data
            .join(format!(".{MANIFEST_FILE}.{}.{n}.tmp", std::process::id()));
        // On a create-new collision we fail without touching the existing file;
        // only a temporary this call created is removed on error.
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        let res = (|| -> Result<()> {
            f.write_all(signed.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, manifest_path(&self.data))?;
            Ok(())
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res?;
        sync_dir(&self.data);
        Ok(())
    }

    /// Newer-only rule with the same-id exception. Returns the installed manifest.
    fn check_fresh(
        &self,
        signed: &SignedManifest,
        m: &Manifest,
        key: &VerifyingKey,
    ) -> Result<Option<Manifest>> {
        match read_manifest(&self.data, key) {
            Ok((cur_signed, cur)) => {
                if cur_signed.id() != signed.id() && !m.is_newer_than(&cur) {
                    bail!(
                        "manifest sequence {} is not newer than installed {}",
                        m.sequence,
                        cur.sequence
                    );
                }
                Ok(Some(cur))
            }
            Err(_) => Ok(None),
        }
    }

    /// Import `signed` (see [`import`]).
    pub fn import<S: ChunkSource>(
        &self,
        signed: &SignedManifest,
        key: &VerifyingKey,
        source: &S,
    ) -> Result<ImportReport> {
        let m = signed.verify(key).map_err(|e| anyhow!("manifest: {e}"))?;
        let installed = self.check_fresh(signed, &m, key)?;
        let cs = m.chunk_size;
        let mut report = ImportReport {
            sequence: m.sequence,
            written: Vec::new(),
            kept: Vec::new(),
            checked: Vec::new(),
        };
        for seg in &m.segments {
            let dst = pack_path(&self.data, seg.seq);
            let want = seg.chunks.len() as u64 * cs as u64;
            match fs::metadata(&dst) {
                Ok(md) if md.len() != want => bail!(
                    "segment {}: existing {} is {} bytes, manifest needs {want}; refusing to replace it",
                    seg.seq,
                    dst.display(),
                    md.len()
                ),
                Ok(_) => {
                    let same_installed = installed
                        .as_ref()
                        .is_some_and(|cur| cur.chunk_size == cs && cur.segments.iter().any(|s| s == seg));
                    if same_installed {
                        // Trust premise: published packs are immutable and verified when written.
                        report.kept.push(seg.seq);
                    } else {
                        check_pack(&dst, seg, cs)?;
                        report.checked.push(seg.seq);
                    }
                }
                Err(_) => {
                    let mut w = self.pack_writer(seg.seq)?;
                    for r in &seg.chunks {
                        let b = source.chunk(&r.root).map_err(|e| anyhow!("segment {}: {e}", seg.seq))?;
                        verify_chunk(r, cs, &b).map_err(|e| anyhow!("segment {}: {e}", seg.seq))?;
                        w.put(r, b.to_vec()).map_err(|e| anyhow!("{e}"))?;
                    }
                    w.commit(seg)?;
                    report.written.push(seg.seq);
                }
            }
        }
        self.install(signed, key)?;
        Ok(report)
    }
}

/// Install a manifest under the publisher lock: `Publisher::open(data)?.install(..)`.
pub fn install_manifest(data: &Path, signed: &SignedManifest, key: &VerifyingKey) -> Result<()> {
    Publisher::open(data)?.install(signed, key)
}

/// A [`ChunkSink`] that writes one segment's pack, obtained from
/// [`Publisher::pack_writer`] (so the publisher lock is held). Hand
/// `&mut writer` to `SegmentBuilder::new(cfg, seq, ..)`, then
/// [`commit`](Self::commit) the descriptor `finish` returned. Dropping it
/// uncommitted removes its tmp file.
pub struct PackWriter<'p> {
    _publisher: &'p Publisher,
    data: PathBuf,
    seq: u64,
    tmp: PathBuf,
    out: Option<BufWriter<File>>,
    refs: Vec<ChunkRef>,
    chunk_len: Option<usize>,
}

impl<'p> PackWriter<'p> {
    /// Exclusive per seq: fails if another writer (or a crashed writer's tmp)
    /// holds `segments/.s{seq}.seg.tmp`, or if the pack is already published.
    fn create(publisher: &'p Publisher, seq: u64) -> Result<Self> {
        let data = publisher.data.as_path();
        fs::create_dir_all(segments_dir(data))?;
        let dst = pack_path(data, seq);
        if dst.exists() {
            bail!("segment {seq}: pack {} already published", dst.display());
        }
        let tmp = tmp_path(data, seq);
        let f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| {
                format!(
                    "segment {seq}: {} exists (another writer, or remove it after a crash)",
                    tmp.display()
                )
            })?;
        let out = BufWriter::with_capacity(1 << 20, f);
        Ok(PackWriter {
            _publisher: publisher,
            data: data.to_path_buf(),
            seq,
            tmp,
            out: Some(out),
            refs: Vec::new(),
            chunk_len: None,
        })
    }

    /// Check the descriptor matches what was written, fsync, and publish
    /// without clobbering: a pack already at the final name is an error.
    pub fn commit(mut self, desc: &SegmentDesc) -> Result<PathBuf> {
        if desc.seq != self.seq {
            bail!(
                "pack for seq {} given descriptor of seq {}",
                self.seq,
                desc.seq
            );
        }
        if desc.chunks != self.refs {
            bail!(
                "pack for seq {}: written chunks differ from the descriptor",
                self.seq
            );
        }
        let out = self.out.take().expect("writer present until commit");
        let f = out.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        let dst = pack_path(&self.data, self.seq);
        // hard_link fails if `dst` exists, so a published pack is never replaced.
        let linked = fs::hard_link(&self.tmp, &dst)
            .with_context(|| format!("segment {}: publishing {}", self.seq, dst.display()));
        let _ = fs::remove_file(&self.tmp);
        linked?;
        sync_dir(&segments_dir(&self.data));
        Ok(dst)
    }
}

impl ChunkSink for PackWriter<'_> {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> index_format::Result<()> {
        if *self.chunk_len.get_or_insert(bytes.len()) != bytes.len() {
            return Err(index_format::Error::Sink(
                "chunks of differing length".into(),
            ));
        }
        let out = self
            .out
            .as_mut()
            .ok_or(index_format::Error::Sink("pack already committed".into()))?;
        out.write_all(&bytes)
            .map_err(|e| index_format::Error::Sink(e.to_string()))?;
        self.refs.push(*r);
        Ok(())
    }
}

impl Drop for PackWriter<'_> {
    fn drop(&mut self) {
        if self.out.take().is_some() {
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

/// What [`import`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub sequence: u64,
    /// Seqs whose pack was written.
    pub written: Vec<u64>,
    /// Seqs the installed manifest already lists identically (length checked, not rehashed).
    pub kept: Vec<u64>,
    /// Seqs whose pack existed for another reason and was hashed and matched.
    pub checked: Vec<u64>,
}

/// Import a signed manifest into the data directory under the publisher lock:
/// `Publisher::open(data)?.import(..)`.
///
/// The manifest must verify with `key` and be newer than an installed manifest
/// (re-importing the installed id only writes missing packs). Per segment: a
/// missing pack is written from `source`, each chunk verified; a wrong-length
/// pack is refused; an exact-length pack the installed manifest lists
/// identically is kept without rehashing; any other existing pack is hashed
/// and refused on mismatch. The manifest is installed last. On error nothing
/// published is replaced and the installed manifest is unchanged.
pub fn import<S: ChunkSource>(
    data: &Path,
    signed: &SignedManifest,
    key: &VerifyingKey,
    source: &S,
) -> Result<ImportReport> {
    Publisher::open(data)?.import(signed, key, source)
}

/// Hash every chunk of an existing pack against `desc`.
fn check_pack(p: &Path, desc: &SegmentDesc, cs: u32) -> Result<()> {
    let f = File::open(p)?;
    // SAFETY: read-only check of a published pack; see `Pack::open`.
    let map = unsafe { Mmap::map(&f) }?;
    for (i, r) in desc.chunks.iter().enumerate() {
        let b = &map[i * cs as usize..(i + 1) * cs as usize];
        if verify_chunk(r, cs, b).is_err() {
            bail!("segment {}: existing {} does not match the manifest at chunk {i}; refusing to replace it", desc.seq, p.display());
        }
    }
    Ok(())
}

const UNKNOWN: u8 = 0;
const GOOD: u8 = 1;
const BAD: u8 = 2;

/// Why a chunk could not be served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkFault {
    /// The bytes do not match the manifest (length, BEP 52 root or SHA-1).
    Corrupt,
}

/// One memory-mapped segment pack with a verification state per chunk.
pub struct Pack {
    seq: u64,
    chunk_size: u32,
    refs: Vec<ChunkRef>,
    mmap: Arc<Mmap>,
    map: Bytes,
    state: Box<[AtomicU8]>,
}

impl Pack {
    /// Map `segments/s{seq}.seg` for `desc`. The file must be exactly
    /// `chunks × chunk_size` bytes. No chunk is read here.
    pub fn open(data: &Path, desc: &SegmentDesc, chunk_size: u32) -> Result<Pack> {
        let p = pack_path(data, desc.seq);
        let f = File::open(&p)
            .with_context(|| format!("segment {}: opening {}", desc.seq, p.display()))?;
        let want = desc.chunks.len() as u64 * chunk_size as u64;
        let have = f.metadata()?.len();
        if have != want {
            bail!(
                "segment {}: {} is {have} bytes, manifest needs {want}",
                desc.seq,
                p.display()
            );
        }
        // SAFETY: packs are immutable once renamed into place (data-directory
        // contract). A writer that truncates a mapped pack would fault the
        // process; content changes are caught by per-chunk verification.
        let map =
            unsafe { Mmap::map(&f) }.with_context(|| format!("segment {}: mmap", desc.seq))?;
        let mmap = Arc::new(map);
        let state = (0..desc.chunks.len())
            .map(|_| AtomicU8::new(UNKNOWN))
            .collect();
        Ok(Pack {
            seq: desc.seq,
            chunk_size,
            refs: desc.chunks.clone(),
            map: Bytes::from_owner(MapOwner(mmap.clone())),
            mmap,
            state,
        })
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn chunk_count(&self) -> usize {
        self.refs.len()
    }

    pub fn chunk_ref(&self, i: usize) -> Option<&ChunkRef> {
        self.refs.get(i)
    }

    /// True if this pack serves exactly the segment `desc` describes: same
    /// seq, chunk size and chunk refs, and a mapping of the exact length.
    pub fn matches(&self, desc: &SegmentDesc, chunk_size: u32) -> bool {
        self.seq == desc.seq
            && self.chunk_size == chunk_size
            && self.refs == desc.chunks
            && self.map.len() as u64 == desc.chunks.len() as u64 * chunk_size as u64
    }

    fn range(&self, i: usize) -> std::ops::Range<usize> {
        let cs = self.chunk_size as usize;
        i * cs..(i + 1) * cs
    }

    /// Zero-copy view of chunk `i`, unverified.
    pub fn raw(&self, i: usize) -> Bytes {
        self.map.slice(self.range(i))
    }

    /// True once chunk `i` has been verified good in this process.
    pub fn is_verified(&self, i: usize) -> bool {
        self.state[i].load(Ordering::Acquire) == GOOD
    }

    /// Zero-copy, verified view of chunk `i`. The first call per chunk hashes
    /// it (and so faults its pages in); call that one off the async runtime.
    pub fn verified(&self, i: usize) -> Result<Bytes, ChunkFault> {
        match self.state[i].load(Ordering::Acquire) {
            GOOD => return Ok(self.raw(i)),
            BAD => return Err(ChunkFault::Corrupt),
            _ => {}
        }
        let b = self.raw(i);
        let ok = verify_chunk(&self.refs[i], self.chunk_size, &b).is_ok();
        self.state[i].store(if ok { GOOD } else { BAD }, Ordering::Release);
        if ok {
            Ok(b)
        } else {
            tracing::error!(seq = self.seq, chunk = i, root = %self.refs[i].root, "chunk fails verification; not served");
            Err(ChunkFault::Corrupt)
        }
    }

    /// Ask the kernel to read chunk `i` ahead (`MADV_WILLNEED`). Does not block.
    pub fn will_need(&self, i: usize) {
        let r = self.range(i);
        let _ = self.mmap.advise_range(Advice::WillNeed, r.start, r.len());
    }
}

/// Owner handed to `Bytes::from_owner`: keeps the mapping alive while any
/// response body still points into it.
struct MapOwner(Arc<Mmap>);

impl AsRef<[u8]> for MapOwner {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
