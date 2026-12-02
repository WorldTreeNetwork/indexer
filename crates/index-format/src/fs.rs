//! Filesystem chunk store (feature `fs`): one file per chunk, named by its hex root.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::chunk::{ChunkId, ChunkRef, ChunkSink, ChunkSource};
use crate::error::{Error, Result};

pub struct FsStore {
    dir: PathBuf,
}

impl FsStore {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(dir.as_ref()).map_err(|e| Error::Io(e.to_string()))?;
        Ok(FsStore { dir: dir.as_ref().to_path_buf() })
    }

    pub fn path(&self, id: &ChunkId) -> PathBuf {
        self.dir.join(id.to_hex())
    }

    pub fn contains(&self, id: &ChunkId) -> bool {
        self.path(id).is_file()
    }
}

impl ChunkSink for FsStore {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> Result<()> {
        let p = self.path(&r.root);
        if p.is_file() {
            return Ok(()); // content-addressed: same id, same bytes
        }
        let tmp = self.dir.join(format!(".{}.tmp", r.root.to_hex()));
        std::fs::write(&tmp, &bytes).map_err(|e| Error::Io(e.to_string()))?;
        std::fs::rename(&tmp, &p).map_err(|e| Error::Io(e.to_string()))
    }
}

impl ChunkSource for FsStore {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        match std::fs::read(self.path(id)) {
            Ok(b) => Ok(b.into()),
            Err(e) if e.kind() == ErrorKind::NotFound => Err(Error::MissingChunk(*id)),
            Err(e) => Err(Error::Io(e.to_string())),
        }
    }
}
