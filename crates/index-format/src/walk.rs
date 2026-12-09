//! Sequential, hash-checked walk of one segment's record section.
//!
//! Point lookups use the directory. A full scan does not: it reads from
//! offset 0 to `dir_offset`, block by block, the same layout `SegmentBuilder`
//! writes. Each chunk is checked (length, BEP 52 root, SHA-1) before any of
//! its bytes are decoded, unless the caller passes chunks that this process
//! has already verified.

use crate::chunk::verify_chunk;
use crate::enc::Read;
use crate::error::{Error, Result};
use crate::record::{decode_entry, Entry};
use crate::segment::{SegmentDesc, BLOCK_HEADER, CODEC_RAW};

/// Untrusted bytes of chunk `index` in one segment. [`SegmentEntries`]
/// verifies them against the segment descriptor before decoding.
pub trait SegmentChunks {
    type Chunk: AsRef<[u8]>;
    fn chunk(&mut self, index: usize) -> Result<Self::Chunk>;
}

/// Closure adapter for [`SegmentChunks`].
pub struct FnChunks<F>(pub F);

impl<F, B> SegmentChunks for FnChunks<F>
where
    F: FnMut(usize) -> Result<B>,
    B: AsRef<[u8]>,
{
    type Chunk = B;
    fn chunk(&mut self, index: usize) -> Result<B> {
        (self.0)(index)
    }
}

/// Entries of one segment, in identifier order, tombstones included.
///
/// Stops after `record_count` entries. Does not read the directory, the
/// infohash index, or the title index. Identifiers must strictly ascend.
pub struct SegmentEntries<'a, C: SegmentChunks> {
    desc: &'a SegmentDesc,
    chunk_size: u32,
    cs: u64,
    fetch: C,
    /// When false, `fetch` must already have verified every chunk it returns
    /// in this process (`verify_chunk` or an equivalent). Decoding still
    /// refuses a buffer that is not `chunk_size` bytes.
    check: bool,
    pos: u64,
    cur: Option<(u64, C::Chunk)>,
    left_in_block: u32,
    left: u32,
    last: Option<String>,
}

impl<'a, C: SegmentChunks> SegmentEntries<'a, C> {
    /// Verify each chunk before decoding any byte of it.
    pub fn open(desc: &'a SegmentDesc, chunk_size: u32, chunks: C) -> Self {
        Self::new(desc, chunk_size, chunks, true)
    }

    /// `chunks` returns bytes this process has already verified against
    /// `desc`. A later caller that passes raw bytes here trusts them.
    pub fn open_preverified(desc: &'a SegmentDesc, chunk_size: u32, chunks: C) -> Self {
        Self::new(desc, chunk_size, chunks, false)
    }

    fn new(desc: &'a SegmentDesc, chunk_size: u32, chunks: C, check: bool) -> Self {
        SegmentEntries {
            left: desc.record_count,
            desc,
            chunk_size,
            cs: u64::from(chunk_size),
            fetch: chunks,
            check,
            pos: 0,
            cur: None,
            left_in_block: 0,
            last: None,
        }
    }

    /// The next entry, or `None` after `record_count` entries.
    pub fn next_entry(&mut self) -> Result<Option<Entry>> {
        if self.cs < BLOCK_HEADER as u64 {
            return Err(Error::Decode("chunk size is smaller than a block header"));
        }
        if self.left == 0 {
            return Ok(None);
        }
        if self.left_in_block == 0 {
            self.open_block()?;
        }
        let e = decode_entry(self)?;
        self.left_in_block -= 1;
        self.left -= 1;
        if let Some(last) = &self.last {
            if e.identifier().as_bytes() <= last.as_bytes() {
                return Err(Error::Decode("identifiers not ascending"));
            }
        }
        self.last = Some(e.identifier().to_owned());
        Ok(Some(e))
    }

    fn open_block(&mut self) -> Result<()> {
        loop {
            if self.pos >= self.desc.dir_offset {
                return Err(Error::Decode("record section overruns the directory"));
            }
            let room = self.cs - self.pos % self.cs;
            if room < BLOCK_HEADER as u64 {
                self.pos += room;
                continue;
            }
            let codec = Read::u8(self)?;
            let count = self.u32le()?;
            if codec == CODEC_RAW && count == 0 {
                // Zero padding up to the chunk boundary.
                let used = self.pos % self.cs;
                if used != 0 {
                    self.pos += self.cs - used;
                }
                continue;
            }
            if codec != CODEC_RAW {
                return Err(Error::UnsupportedCodec(codec));
            }
            self.left_in_block = count;
            return Ok(());
        }
    }

    fn load(&mut self, ci: u64) -> Result<()> {
        if self.cur.as_ref().is_some_and(|(c, _)| *c == ci) {
            return Ok(());
        }
        let idx = usize::try_from(ci).map_err(|_| Error::Decode("chunk index overflows"))?;
        let Some(r) = self.desc.chunks.get(idx).copied() else {
            return Err(Error::Decode("offset beyond segment"));
        };
        let bytes = self.fetch.chunk(idx)?;
        if self.check {
            verify_chunk(&r, self.chunk_size, bytes.as_ref())?;
        } else if bytes.as_ref().len() != self.chunk_size as usize {
            return Err(Error::ChunkMismatch(r.root));
        }
        self.cur = Some((ci, bytes));
        Ok(())
    }
}

impl<C: SegmentChunks> Read for SegmentEntries<'_, C> {
    fn u8(&mut self) -> Result<u8> {
        if self.pos >= self.desc.dir_offset {
            return Err(Error::Decode("record section overruns the directory"));
        }
        let ci = self.pos / self.cs;
        let off = (self.pos % self.cs) as usize;
        self.load(ci)?;
        let b = self.cur.as_ref().unwrap().1.as_ref();
        let byte = *b.get(off).ok_or(Error::Decode("offset beyond chunk"))?;
        self.pos += 1;
        Ok(byte)
    }

    fn remaining(&self) -> u64 {
        self.desc.dir_offset.saturating_sub(self.pos)
    }

    fn read_into(&mut self, buf: &mut [u8]) -> Result<()> {
        if buf.len() as u64 > self.remaining() {
            return Err(Error::Decode("length exceeds the record section"));
        }
        let mut done = 0;
        while done < buf.len() {
            let ci = self.pos / self.cs;
            let off = (self.pos % self.cs) as usize;
            self.load(ci)?;
            let b = self.cur.as_ref().unwrap().1.as_ref();
            let n = (b.len() - off).min(buf.len() - done);
            if n == 0 {
                return Err(Error::Decode("offset beyond chunk"));
            }
            buf[done..done + n].copy_from_slice(&b[off..off + n]);
            done += n;
            self.pos += n as u64;
        }
        Ok(())
    }

    fn skip(&mut self, n: u64) -> Result<()> {
        if n > self.remaining() {
            return Err(Error::Decode("length exceeds the record section"));
        }
        self.pos += n;
        Ok(())
    }
}
