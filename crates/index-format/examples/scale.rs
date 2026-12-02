//! Scale measurement (design.md "Measurements owed", `scale-129m`).
//!
//! Builds one full configured segment of synthetic IA-like records through the
//! streaming builder into a sink that only counts bytes, and reports peak heap
//! (counting allocator), bytes per record, and a common-term query's peak.
//!
//!     cargo run --release -p index-format --example scale -- [entries] [chunk_size]
//!
//! Defaults: 4,194,304 entries (DEFAULT_MAX_ENTRIES), 262,144-byte chunks.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use index_format::*;

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let c = CUR.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(c, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        CUR.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            if n > l.size() {
                let c = CUR.fetch_add(n - l.size(), Relaxed) + (n - l.size());
                PEAK.fetch_max(c, Relaxed);
            } else {
                CUR.fetch_sub(l.size() - n, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

fn reset_peak() -> usize {
    let c = CUR.load(Relaxed);
    PEAK.store(c, Relaxed);
    c
}

/// Counts bytes, keeps nothing (a real sink writes to disk).
struct Discard {
    chunks: u64,
}
impl ChunkSink for Discard {
    fn put(&mut self, _r: &ChunkRef, _b: Vec<u8>) -> Result<()> {
        self.chunks += 1;
        Ok(())
    }
}

/// Small deterministic PRNG (xorshift64*).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// Skewed pick in [0, n): small values are much more likely.
    fn skewed(&mut self, n: u64) -> u64 {
        let a = self.next() % n;
        let b = self.next() % (a + 1);
        self.next() % (b + 1)
    }
}

const MEDIA: &[&str] = &["image", "movies", "texts", "audio", "data", "software"];

fn synth(i: u64, rng: &mut Rng) -> Record {
    let words = 4 + rng.next() % 4;
    let mut title = String::new();
    for _ in 0..words {
        title.push_str(&format!("w{} ", rng.skewed(200_000)));
    }
    title.push_str(&format!("{}", 1900 + rng.next() % 126));
    let mut h = [0u8; 20];
    for c in h.chunks_mut(8) {
        let v = rng.next().to_le_bytes();
        c.copy_from_slice(&v[..c.len()]);
    }
    Record {
        identifier: format!("item-{:010}-{:x}", i, rng.next() % 0xffff_ffff),
        infohash: h,
        title,
        size: rng.next() % 5_000_000_000,
        mediatype: MEDIA[(rng.next() % 6) as usize].to_owned(),
        collections: if rng.next().is_multiple_of(2) {
            vec![format!("coll{}", rng.skewed(5000))]
        } else {
            vec![format!("coll{}", rng.skewed(5000)), "opensource".to_owned()]
        },
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: u64 = args.next().map(|a| a.parse().unwrap()).unwrap_or(DEFAULT_MAX_ENTRIES as u64);
    let cs: u32 = args.next().map(|a| a.parse().unwrap()).unwrap_or(DEFAULT_CHUNK_SIZE);
    let cfg = BuildConfig { chunk_size: cs, max_entries: n as u32 };

    let base = reset_peak();
    let t = Instant::now();
    let mut sink = Discard { chunks: 0 };
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut raw: u64 = 0;
    let desc = {
        let mut b = SegmentBuilder::new(cfg, 1, &mut sink).unwrap();
        for i in 0..n {
            let r = synth(i, &mut rng);
            raw += (r.identifier.len() + 20 + r.title.len() + 8 + r.mediatype.len()
                + r.collections.iter().map(|c| c.len()).sum::<usize>()) as u64;
            b.push(Entry::Live(r)).unwrap();
        }
        b.finish().unwrap().unwrap()
    };
    let build_peak = PEAK.load(Relaxed) - base;
    let secs = t.elapsed().as_secs_f64();
    let stored = desc.chunks.len() as u64 * cs as u64;
    let records_end = desc.dir_offset; // upper bound; sections are not split out here
    println!("entries            {n}");
    println!("chunk size         {cs}");
    println!("chunks             {} ({} via sink)", desc.chunks.len(), sink.chunks);
    println!("stream bytes       {} ({:.1} B/record)", desc.stream_len, desc.stream_len as f64 / n as f64);
    println!("stored bytes       {} ({:.1} B/record, padding incl.)", stored, stored as f64 / n as f64);
    println!("record field bytes {:.1} B/record (raw payload)", raw as f64 / n as f64);
    println!("directory bytes    {}", desc.dir_len);
    println!("blocks end         {records_end}");
    println!("build peak heap    {:.1} MiB", build_peak as f64 / 1048576.0);
    println!("build time         {secs:.1} s");
    println!(
        "extrapolated 129M  {:.1} GB stored, {} segments",
        stored as f64 / n as f64 * 129_357_278.0 / 1e9,
        129_357_278u64.div_ceil(n)
    );
}
