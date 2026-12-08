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

// ---------------------------------------------------------------- ranked search helpers

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use index_server::ranked::{SearchConfig, Stage, TestHook};

/// Small, fast ranked-search settings for tests.
pub fn search_cfg() -> SearchConfig {
    SearchConfig {
        index_threads: 1,
        search_threads: 2,
        writer_heap_bytes: 15_000_000,
        ..SearchConfig::default()
    }
}

/// Wait until the published ranked reader reflects at least `seq`.
pub async fn wait_ranked(s: &RunningServer, seq: u64) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if s.state()
            .edition()
            .ranked
            .as_ref()
            .is_some_and(|r| r.sequence() >= seq)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "ranked index for sequence {seq} not ready; stats {:?}",
            s.state().ranked().stats()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Poll `f` until true (async-friendly), failing after `secs`.
pub async fn eventually(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A one-shot pause at the first stage matching a predicate.
pub struct Pause {
    reached: Mutex<mpsc::Receiver<Stage>>,
    release: Mutex<Option<mpsc::Sender<()>>>,
}

impl Pause {
    /// Wait (async-friendly) until the hook is blocked at its stage.
    pub async fn reached(&self) -> Stage {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(s) = self.reached.lock().unwrap().try_recv() {
                return s;
            }
            assert!(Instant::now() < deadline, "pause never reached");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Let the paused work continue (idempotent).
    pub fn release(&self) {
        if let Some(tx) = self.release.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for Pause {
    fn drop(&mut self) {
        self.release();
    }
}

/// A hook that blocks once at the first stage matching `pred`, plus an
/// observer called at every stage first.
pub fn pause_at(
    pred: impl Fn(&Stage) -> bool + Send + Sync + 'static,
    observe: impl Fn(&Stage) + Send + Sync + 'static,
) -> (TestHook, Arc<Pause>) {
    let (rtx, rrx) = mpsc::channel();
    let (ltx, lrx) = mpsc::channel::<()>();
    let armed = AtomicBool::new(true);
    let rtx = Mutex::new(rtx);
    let lrx = Mutex::new(lrx);
    let hook = TestHook(Arc::new(move |s: Stage| {
        observe(&s);
        if pred(&s) && armed.swap(false, Ordering::SeqCst) {
            let _ = rtx.lock().unwrap().send(s);
            let _ = lrx.lock().unwrap().recv_timeout(Duration::from_secs(120));
        }
    }));
    (
        hook,
        Arc::new(Pause {
            reached: Mutex::new(rrx),
            release: Mutex::new(Some(ltx)),
        }),
    )
}

/// Copy a directory tree (a crash image of a data directory).
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let Ok(e) = e else { continue };
        let p = e.path();
        let dst = to.join(e.file_name());
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            copy_dir(&p, &dst);
        } else if ft.is_file() {
            // A file deleted mid-copy simply is not in the image.
            let _ = std::fs::copy(&p, &dst);
        }
    }
}

/// Start a server on `dir` with `key` and the given search settings.
pub async fn serve_search(
    dir: &Path,
    key: index_format::VerifyingKey,
    search: SearchConfig,
) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(dir, key)
    };
    cfg.search = search;
    start(cfg).await.unwrap()
}

/// One hook that runs each of `hooks` in order at every stage (so a test can
/// stage several one-shot pauses: `pause_at` arms once).
pub fn compose(hooks: Vec<TestHook>) -> TestHook {
    TestHook(Arc::new(move |s: Stage| {
        for h in &hooks {
            (h.0)(s)
        }
    }))
}
