#![allow(dead_code)]

use std::path::Path;

use index_format::{BuildConfig, Entry, MemStore, Record, SegmentBuilder, SegmentDesc};
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::{start, Config, RunningServer};

pub const CS: u32 = 16 * 1024;

pub fn live(rs: Vec<Record>) -> Vec<Entry> {
    rs.into_iter().map(Entry::Live).collect()
}

/// Two base segments (max 1000 entries) of 1500 synthetic records.
pub fn base_fixture(dir: &Path) -> Fixture {
    Fixture::create(dir, test_key(7), CS, 1000, live(synthetic_records(1500))).unwrap()
}

pub fn record(id: &str, h: u8, title: &str) -> Record {
    Record {
        identifier: id.to_string(),
        infohash: [h; 20],
        title: title.to_string(),
        size: 42,
        mediatype: "texts".to_string(),
        collections: vec!["a".to_string(), "b".to_string()],
    }
}

/// Build one segment `seq` into a MemStore (not into the data directory).
pub fn build_mem(
    cfg: BuildConfig,
    seq: u64,
    entries: Vec<Entry>,
    store: &mut MemStore,
) -> SegmentDesc {
    let mut b = SegmentBuilder::new(cfg, seq, store).unwrap();
    for e in entries {
        b.push(e).unwrap();
    }
    b.finish().unwrap().unwrap()
}

pub async fn serve(f: &Fixture) -> RunningServer {
    let cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    start(cfg).await.unwrap()
}

pub fn url(s: &RunningServer, path: &str) -> String {
    format!("http://{}{}", s.http_addr(), path)
}
