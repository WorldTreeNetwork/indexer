//! Verify a signed manifest with the deployed publisher key and print every chunk root.
use anyhow::{Context, Result};
use index_format::{chunk::ChunkId, SignedManifest, VerifyingKey};

const PUBLISHER: &str = "e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772";

fn main() -> Result<()> {
    let path = std::env::args().nth(1).context("roots MANIFEST")?;
    let signed = SignedManifest::from_bytes(std::fs::read(path)?)?;
    let key = ChunkId::from_hex(PUBLISHER).context("publisher key")?;
    let manifest = signed.verify(&VerifyingKey::from_bytes(&key.0)?)?;
    eprintln!(
        "manifest {} sequence {} segments {} chunk_size {} entries {}",
        ChunkId(signed.id()).to_hex(),
        manifest.sequence,
        manifest.segments.len(),
        manifest.chunk_size,
        manifest.segments.iter().map(|s| u64::from(s.record_count)).sum::<u64>()
    );
    for r in manifest.chunk_refs() {
        println!("{}", r.root.to_hex());
    }
    Ok(())
}
