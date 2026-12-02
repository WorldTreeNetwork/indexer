//! Small signed data directories for tests, demos and other lanes' fixtures.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use index_format::{
    BuildConfig, Entry, Manifest, Record, SegmentBuilder, SegmentDesc, SignedManifest, SigningKey,
    VerifyingKey,
};

use crate::store::Publisher;

/// Deterministic test publisher key.
pub fn test_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

/// `n` synthetic records `item-000000..`, ascending, with varied titles.
pub fn synthetic_records(n: usize) -> Vec<Record> {
    const WORDS: [&str; 12] = [
        "live", "concert", "radio", "film", "jazz", "archive", "news", "lecture", "silent", "1923",
        "night", "blues",
    ];
    (0..n)
        .map(|i| {
            let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
            let mut infohash = [0u8; 20];
            for b in infohash.iter_mut() {
                x ^= x >> 33;
                x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
                *b = x as u8;
            }
            Record {
                identifier: format!("item-{i:06}"),
                infohash,
                title: format!(
                    "{} {} {} #{i}",
                    WORDS[i % 12],
                    WORDS[(i / 12) % 12],
                    WORDS[(i * 7) % 12]
                ),
                size: 1000 + i as u64 * 17,
                mediatype: if i % 3 == 0 { "audio" } else { "movies" }.to_string(),
                collections: vec!["opensource".to_string()],
            }
        })
        .collect()
}

/// Build segments `first_seq..` into packs under `data` (entries must ascend).
pub fn write_segments(
    data: &Path,
    cfg: BuildConfig,
    first_seq: u64,
    entries: Vec<Entry>,
) -> Result<Vec<SegmentDesc>> {
    let publisher = Publisher::open(data)?;
    let mut out = Vec::new();
    let mut it = entries.into_iter().peekable();
    let mut seq = first_seq;
    while it.peek().is_some() {
        let mut w = publisher.pack_writer(seq)?;
        let desc = {
            let mut b = SegmentBuilder::new(cfg, seq, &mut w).map_err(|e| anyhow!("{e}"))?;
            while !b.is_full() {
                match it.next() {
                    Some(e) => b.push(e).map_err(|e| anyhow!("{e}"))?,
                    None => break,
                }
            }
            b.finish()
                .map_err(|e| anyhow!("{e}"))?
                .expect("non-empty segment")
        };
        w.commit(&desc)?;
        out.push(desc);
        seq += 1;
    }
    Ok(out)
}

/// A data directory with a signed lineage the test can extend.
pub struct Fixture {
    pub dir: PathBuf,
    pub key: SigningKey,
    pub cfg: BuildConfig,
    pub signed: SignedManifest,
    pub manifest: Manifest,
}

impl Fixture {
    /// Base segments from `entries` (seq 1..), manifest sequence 1, installed.
    pub fn create(
        dir: impl Into<PathBuf>,
        key: SigningKey,
        chunk_size: u32,
        max_entries: u32,
        entries: Vec<Entry>,
    ) -> Result<Fixture> {
        let dir = dir.into();
        let cfg = BuildConfig {
            chunk_size,
            max_entries,
        };
        let segs = write_segments(&dir, cfg, 1, entries)?;
        let mut m = Manifest::genesis(key.verifying_key().to_bytes(), chunk_size, 1_700_000_000);
        m.sequence = 1;
        m.segments = segs;
        let signed = m.sign(&key).map_err(|e| anyhow!("{e}"))?;
        crate::store::install_manifest(&dir, &signed, &key.verifying_key())?;
        Ok(Fixture {
            dir,
            key,
            cfg,
            signed,
            manifest: m,
        })
    }

    pub fn public_key(&self) -> VerifyingKey {
        self.key.verifying_key()
    }

    /// Next seq above every segment.
    pub fn next_seq(&self) -> u64 {
        self.manifest.max_seq().unwrap_or(0) + 1
    }

    /// Sign the successor with `segments`, without installing it.
    pub fn successor(&self, segments: Vec<SegmentDesc>) -> Result<(SignedManifest, Manifest)> {
        let m = self
            .manifest
            .successor(self.signed.id(), segments, self.manifest.created_unix + 1);
        let s = m.sign(&self.key).map_err(|e| anyhow!("{e}"))?;
        Ok((s, m))
    }

    /// Append a delta segment of `entries`, sign the successor, install it.
    pub fn append_delta(&mut self, entries: Vec<Entry>) -> Result<()> {
        let segs = write_segments(&self.dir, self.cfg, self.next_seq(), entries)?;
        let mut all = self.manifest.segments.clone();
        all.extend(segs);
        let (s, m) = self.successor(all)?;
        crate::store::install_manifest(&self.dir, &s, &self.key.verifying_key())?;
        self.signed = s;
        self.manifest = m;
        Ok(())
    }

    /// Advance to an already-signed manifest (tests that build their own).
    pub fn adopt(&mut self, signed: SignedManifest, manifest: Manifest) {
        self.signed = signed;
        self.manifest = manifest;
    }
}
