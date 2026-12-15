//! Off-host copy of a sealed library snapshot in a content-addressed blob door.
//!
//! The door stores bytes under the base58 Blake3 of those bytes and refuses a
//! mismatch. Two blobs describe one sealed sweep: the stored snapshot file, and
//! a small bundle naming the head and the snapshot's hash. The bundle hash is
//! all an operator needs to restore into a clean directory.
use crate::library::{atomic, sync_dir};
use anyhow::{bail, Context, Result};
use library_format::{snapshot_name, Head, Reader};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const KIND: &str = "worldtree-library-bundle";
const BUNDLE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bundle {
    pub kind: String,
    pub version: u32,
    pub head: Head,
    pub snapshot_b3: String,
}
/// Local record that a sweep is archived. Never read by the index server.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Archived {
    pub sweep: String,
    pub sha256: String,
    pub snapshot_b3: String,
    pub bundle_b3: String,
}
fn b58(hash: &blake3::Hash) -> String {
    bs58::encode(hash.as_bytes()).into_string()
}
fn valid(hash: &str) -> bool {
    bs58::decode(hash)
        .into_vec()
        .is_ok_and(|bytes| bytes.len() == 32)
}
fn hash_file(path: &Path) -> Result<(String, u64)> {
    let mut hasher = blake3::Hasher::new();
    let n = std::io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok((b58(&hasher.finalize()), n))
}
pub struct Door {
    client: reqwest::blocking::Client,
    base: String,
}
impl Door {
    pub fn new(base: &str) -> Result<Self> {
        Ok(Self {
            // A multi-gigabyte transfer has no useful total deadline, and the door answers a PUT
            // only after its own upload. A dead peer ends the connection; a door that stays
            // connected and silent does not, so run this under a supervisor timeout.
            client: reqwest::blocking::Client::builder()
                .timeout(None)
                .connect_timeout(Duration::from_secs(30))
                .build()?,
            base: base.trim_end_matches('/').to_owned(),
        })
    }
    fn url(&self, hash: &str) -> String {
        format!("{}/storage/blob/b3/{hash}", self.base)
    }
    pub fn has(&self, hash: &str) -> Result<bool> {
        let status = self.client.head(self.url(hash)).send()?.status();
        match status.as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            other => bail!("blob door HEAD {other}"),
        }
    }
    fn put(&self, hash: &str, body: reqwest::blocking::Body) -> Result<()> {
        let r = self
            .client
            .put(self.url(hash))
            .header("content-type", "application/octet-stream")
            .body(body)
            .send()?;
        if !r.status().is_success() {
            bail!("blob door PUT {}", r.status().as_u16());
        }
        Ok(())
    }
    /// Copy at most `limit` bytes of the blob into `out`; refuse a body whose Blake3 is not `hash`.
    fn get(&self, hash: &str, limit: u64, out: &mut dyn Write) -> Result<u64> {
        let r = self.client.get(self.url(hash)).send()?;
        if !r.status().is_success() {
            bail!("blob door GET {}", r.status().as_u16());
        }
        let mut hasher = blake3::Hasher::new();
        let mut body = r.take(limit.saturating_add(1));
        let mut buf = vec![0u8; 1 << 16];
        let mut n = 0u64;
        loop {
            let read = body.read(&mut buf)?;
            if read == 0 {
                break;
            }
            n += read as u64;
            if n > limit {
                bail!("blob exceeds expected length");
            }
            hasher.update(&buf[..read]);
            out.write_all(&buf[..read])?;
        }
        if b58(&hasher.finalize()) != hash {
            bail!("blob does not match its hash");
        }
        Ok(n)
    }
}
/// Upload the installed snapshot and its bundle. Verifies the local snapshot first. Idempotent.
pub fn archive(dir: &Path, door: &Door) -> Result<Archived> {
    let head = Reader::open(dir)?.head;
    let record = dir.join("archive.json");
    if let Ok(bytes) = fs::read(&record) {
        if let Ok(done) = serde_json::from_slice::<Archived>(&bytes) {
            if done.sweep == head.sweep
                && done.sha256 == head.sha256
                && valid(&done.snapshot_b3)
                && valid(&done.bundle_b3)
                && door.has(&done.snapshot_b3)?
                && door.has(&done.bundle_b3)?
            {
                return Ok(done);
            }
        }
    }
    let path = dir.join("snapshots").join(&head.file);
    let (snapshot_b3, len) = hash_file(&path)?;
    if len != head.bytes {
        bail!("library snapshot length changed while archiving");
    }
    if !door.has(&snapshot_b3)? {
        door.put(
            &snapshot_b3,
            reqwest::blocking::Body::from(File::open(&path)?),
        )?;
    }
    let bundle = serde_json::to_vec(&Bundle {
        kind: KIND.into(),
        version: 1,
        head: head.clone(),
        snapshot_b3: snapshot_b3.clone(),
    })?;
    let bundle_b3 = b58(&blake3::hash(&bundle));
    if !door.has(&bundle_b3)? {
        door.put(&bundle_b3, reqwest::blocking::Body::from(bundle))?;
    }
    let done = Archived {
        sweep: head.sweep,
        sha256: head.sha256,
        snapshot_b3,
        bundle_b3,
    };
    atomic(&record, &serde_json::to_vec(&done)?)?;
    Ok(done)
}
/// Rebuild a clean library directory from a bundle hash. Installs the head only after the
/// fetched snapshot passes the same complete verification as any other open.
pub fn restore(dir: &Path, door: &Door, bundle_b3: &str) -> Result<Head> {
    if !valid(bundle_b3) {
        bail!("bundle hash is not a base58 Blake3");
    }
    fs::create_dir_all(dir)?;
    for name in ["library.json", "sweep.json", "pages"] {
        if dir.join(name).exists() {
            bail!("restore needs a clean library directory; found {name}");
        }
    }
    let mut bytes = Vec::new();
    door.get(bundle_b3, BUNDLE_BYTES, &mut bytes)?;
    let bundle: Bundle = serde_json::from_slice(&bytes).context("invalid library bundle")?;
    let head = bundle.head;
    if bundle.kind != KIND
        || bundle.version != 1
        || !valid(&bundle.snapshot_b3)
        || head.sweep.is_empty()
        || !head.sweep.bytes().all(|b| b.is_ascii_hexdigit())
        || snapshot_name(head.version, &head.sweep).as_deref() != Some(head.file.as_str())
    {
        bail!("unsupported or unsafe library bundle");
    }
    let snapshots = dir.join("snapshots");
    fs::create_dir_all(&snapshots)?;
    let tmp = snapshots.join(format!("{}.tmp", head.sweep));
    let fetched = (|| -> Result<()> {
        let mut file = File::create(&tmp)?;
        let n = door.get(&bundle.snapshot_b3, head.bytes, &mut file)?;
        if n != head.bytes {
            bail!("restored snapshot length differs from its head");
        }
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = fetched {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, snapshots.join(&head.file))?;
    sync_dir(&snapshots)?;
    if let Err(e) = Reader::from_head(dir, head.clone()) {
        let _ = fs::remove_file(snapshots.join(&head.file));
        return Err(e.context("restored snapshot failed verification"));
    }
    atomic(&dir.join("library.json"), &serde_json::to_vec(&head)?)?;
    atomic(
        &dir.join("archive.json"),
        &serde_json::to_vec(&Archived {
            sweep: head.sweep.clone(),
            sha256: head.sha256.clone(),
            snapshot_b3: bundle.snapshot_b3,
            bundle_b3: bundle_b3.into(),
        })?,
    )?;
    Ok(head)
}
