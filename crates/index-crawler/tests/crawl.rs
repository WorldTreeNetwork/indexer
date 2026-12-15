//! Local-only crawl tests. Nothing here contacts archive.org.

use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use index_crawler::options::{Mode, Options};
use index_crawler::scrape::{encode_cursor, query_param};
use index_crawler::{
    lookup, public_hex, run, Hooks, ManualClock, ScrapeRequest, ScrapeResponse, ScrapeTransport,
};
use index_format::SigningKey;
use index_server::store::{self, Publisher};
use serde_json::{json, Value};

fn key() -> SigningKey {
    SigningKey::from_bytes(&[0xA5; 32])
}

fn opts(data: &Path, state: &Path) -> Options {
    Options {
        data: data.to_path_buf(),
        state: state.to_path_buf(),
        scrape_url: "http://127.0.0.1/scrape".to_string(),
        chunk_size: 16 * 1024,
        max_entries: 100,
        page_size: 10,
        min_interval: Duration::ZERO,
        min_percent: 90,
        rollup_after: 0,
        overlap: Duration::from_secs(48 * 3600),
        ..Options::default()
    }
}

fn item(id: &str, n: u8) -> Value {
    json!({
        "identifier": id,
        "btih": format!("{:02x}", n).repeat(20),
        "title": id,
        "item_size": 1000 + u64::from(n),
        "mediatype": "movies",
        "collection": ["opensource"],
        "oai_updatedate": ["2024-06-01T00:00:00Z"],
    })
}

fn item_dated(id: &str, n: u8, day: &str) -> Value {
    let mut v = item(id, n);
    v["oai_updatedate"] = json!([format!("{day}T00:00:00Z")]);
    v
}

struct Gate {
    entered: Arc<(Mutex<bool>, Condvar)>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    fn enter(&self) {
        {
            let mut g = self.entered.0.lock().unwrap();
            *g = true;
            self.entered.1.notify_all();
        }
        let mut g = self.release.0.lock().unwrap();
        while !*g {
            g = self.release.1.wait(g).unwrap();
        }
    }
}

enum Prelude {
    Status { code: u16, retry_after: Option<u64> },
    Boom,
}

struct Script {
    pages: Vec<Vec<Value>>,
    refresh: Vec<Vec<Vec<Value>>>,
    refresh_i: usize,
    replay_first: bool,
    prelude: VecDeque<Prelude>,
    total: u64,
    gets: u32,
    seen_urls: Vec<String>,
    saw_cache: bool,
    saw_ua: String,
    gate: Option<Gate>,
}

impl Script {
    fn new(pages: Vec<Vec<Value>>) -> Self {
        Self {
            pages,
            refresh: Vec::new(),
            refresh_i: 0,
            replay_first: false,
            prelude: VecDeque::new(),
            total: 1,
            gets: 0,
            seen_urls: Vec::new(),
            saw_cache: false,
            saw_ua: String::new(),
            gate: None,
        }
    }
}

impl ScrapeTransport for Script {
    fn get(&mut self, request: &ScrapeRequest) -> Result<ScrapeResponse> {
        self.gets += 1;
        self.seen_urls.push(request.url.to_string());
        self.saw_cache = request.cache_control == "no-cache" && request.pragma == "no-cache";
        self.saw_ua = request.user_agent.to_string();
        if let Some(gate) = &self.gate {
            gate.enter();
        }
        if let Some(prelude) = self.prelude.pop_front() {
            return match prelude {
                Prelude::Boom => Err(anyhow!("connection reset")),
                Prelude::Status { code, retry_after } => {
                    let mut headers = Vec::new();
                    if let Some(secs) = retry_after {
                        headers.push(("retry-after".to_string(), secs.to_string()));
                    }
                    Ok(ScrapeResponse {
                        status: code,
                        headers,
                        body: Vec::new(),
                    })
                }
            };
        }
        let query = query_param(request.url, "q").unwrap_or_default();
        let refresh = query.contains("oai_updatedate:");
        let cursor = query_param(request.url, "cursor");
        let pages: &[Vec<Value>] = if refresh {
            if self.refresh_i >= self.refresh.len() {
                return Ok(body_of(
                    json!({"items": [], "count": 0, "total": self.total}),
                ));
            }
            let pages = &self.refresh[self.refresh_i];
            let index = page_index(pages, cursor.as_deref());
            if index + 1 >= pages.len() {
                self.refresh_i += 1;
            }
            return Ok(page_response(pages, index, self.total, false));
        } else {
            &self.pages
        };
        let index = if self.replay_first {
            0
        } else {
            page_index(pages, cursor.as_deref())
        };
        Ok(page_response(pages, index, self.total, false))
    }
}

fn page_index(pages: &[Vec<Value>], cursor: Option<&str>) -> usize {
    let Some(cursor) = cursor else { return 0 };
    let Some(sorter) = decode_for_test(cursor) else {
        return 0;
    };
    pages
        .iter()
        .position(|page| last_identifier(page).as_deref() == Some(sorter.as_str()))
        .map(|i| i + 1)
        .unwrap_or(0)
}

fn last_identifier(page: &[Value]) -> Option<String> {
    page.iter().rev().find_map(|item| {
        item.get("identifier")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

fn decode_for_test(cursor: &str) -> Option<String> {
    // The client encodes this. Decoding here only picks the next fixture page.
    let bytes = b64_decode(cursor)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value
        .as_array()?
        .first()?
        .get("identifierSorter")?
        .as_str()
        .map(str::to_string)
}

fn page_response(pages: &[Vec<Value>], index: usize, total: u64, _replay: bool) -> ScrapeResponse {
    if index >= pages.len() {
        return body_of(json!({"items": [], "count": 0, "total": total}));
    }
    let items = &pages[index];
    let mut body = json!({"items": items, "count": items.len(), "total": total});
    if index + 1 < pages.len() {
        if let Some(last) = last_identifier(items) {
            body["cursor"] = json!(encode_cursor(&last));
        }
    }
    body_of(body)
}

fn body_of(value: Value) -> ScrapeResponse {
    ScrapeResponse {
        status: 200,
        headers: Vec::new(),
        body: serde_json::to_vec(&value).unwrap(),
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = s
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for b in bytes {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn crawl(opts: &Options, script: &mut Script, hooks: &mut Hooks) -> Result<index_crawler::Report> {
    let mut clock = ManualClock::default();
    let report = run(opts, &key(), script, &mut clock, hooks)?;
    let _ = clock;
    Ok(report)
}

fn crawl_clock(
    opts: &Options,
    script: &mut Script,
    hooks: &mut Hooks,
    clock: &mut ManualClock,
) -> Result<index_crawler::Report> {
    run(opts, &key(), script, clock, hooks)
}

fn packs(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let seg = dir.join("segments");
    if !seg.exists() {
        return out;
    }
    for ent in fs::read_dir(seg).unwrap() {
        let ent = ent.unwrap();
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.ends_with(".seg") {
            out.push((name, fs::read(ent.path()).unwrap()));
        }
    }
    out.sort();
    out
}

fn manifest(dir: &Path) -> Vec<u8> {
    fs::read(store::manifest_path(dir)).unwrap()
}

fn contains_bytes(dir: &Path, needle: &[u8]) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(rd) = fs::read_dir(&path) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = fs::read(&p) {
                if bytes.windows(needle.len()).any(|w| w == needle) {
                    return true;
                }
            }
        }
    }
    false
}

#[test]
fn resume_after_checkpoint_matches_a_clean_run() {
    let pages = vec![
        vec![item("a", 1), item("b", 2)],
        vec![item("c", 3), item("d", 4)],
        vec![item("e", 5)],
    ];
    let clean = tempfile::tempdir().unwrap();
    let data_c = clean.path().join("data");
    let state_c = clean.path().join("state");
    let mut script = Script::new(pages.clone());
    crawl(&opts(&data_c, &state_c), &mut script, &mut Hooks::default()).unwrap();

    let killed = tempfile::tempdir().unwrap();
    let data = killed.path().join("data");
    let state = killed.path().join("state");
    let mut script = Script::new(pages);
    let mut hooks = Hooks {
        stop_after_pages: Some(1),
        ..Hooks::default()
    };
    let err = crawl(&opts(&data, &state), &mut script, &mut hooks).unwrap_err();
    assert!(
        err.to_string().contains("stopped after checkpoint"),
        "{err}"
    );
    hooks.stop_after_pages = None;
    crawl(&opts(&data, &state), &mut script, &mut hooks).unwrap();
    assert_eq!(packs(&data), packs(&data_c));
    assert_eq!(manifest(&data), manifest(&data_c));
    assert!(lookup(&data, &key().verifying_key(), "e")
        .unwrap()
        .is_some());
}

#[test]
fn resume_before_publish_and_mid_segment_match() {
    let pages = vec![vec![item("a", 1), item("b", 2), item("c", 3)]];
    let clean = tempfile::tempdir().unwrap();
    let data_c = clean.path().join("data");
    let state_c = clean.path().join("state");
    let mut optsc = opts(&data_c, &state_c);
    optsc.max_entries = 1;
    crawl(
        &optsc,
        &mut Script::new(pages.clone()),
        &mut Hooks::default(),
    )
    .unwrap();

    let mid = tempfile::tempdir().unwrap();
    let data = mid.path().join("data");
    let state = mid.path().join("state");
    let mut o = opts(&data, &state);
    o.max_entries = 1;
    let mut hooks = Hooks {
        stop_before_publish: true,
        ..Hooks::default()
    };
    assert!(crawl(&o, &mut Script::new(pages.clone()), &mut hooks).is_err());
    hooks.stop_before_publish = false;
    crawl(&o, &mut Script::new(pages.clone()), &mut hooks).unwrap();
    assert_eq!(packs(&data), packs(&data_c));

    let cut = tempfile::tempdir().unwrap();
    let data = cut.path().join("data");
    let state = cut.path().join("state");
    let mut o = opts(&data, &state);
    o.max_entries = 1;
    let mut hooks = Hooks {
        stop_after_segments: Some(1),
        ..Hooks::default()
    };
    assert!(crawl(&o, &mut Script::new(pages.clone()), &mut hooks).is_err());
    hooks.stop_after_segments = None;
    crawl(&o, &mut Script::new(pages), &mut hooks).unwrap();
    assert_eq!(packs(&data), packs(&data_c));
    assert_eq!(manifest(&data), manifest(&data_c));
}

#[test]
fn replayed_page_is_not_spooled() {
    let pages = vec![vec![item("a", 1), item("b", 2)], vec![item("c", 3)]];
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(pages);
    script.replay_first = true;
    let mut clock = ManualClock::default();
    let err = crawl_clock(
        &opts(&data, &state),
        &mut script,
        &mut Hooks::default(),
        &mut clock,
    )
    .unwrap_err();
    assert!(err.to_string().contains("does not advance"), "{err}");
    assert_eq!(
        clock.sleeps,
        vec![
            Duration::from_secs(1),
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(8),
            Duration::from_secs(16),
            Duration::from_secs(32),
            Duration::from_secs(64),
        ]
    );
    let crawl: Value =
        serde_json::from_slice(&fs::read(state.join("crawl.json")).unwrap()).unwrap();
    assert_eq!(crawl["next_page"], 1);
    assert!(state.join("pages/00000000.page").is_file());
    assert!(!state.join("pages/00000001.page").exists());
    assert!(!store::manifest_path(&data).exists());
}

#[test]
fn shrink_guard_refuses_eight_and_allows_nine() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let ten: Vec<_> = (0..10).map(|i| item(&format!("i{i:02}"), i)).collect();
    let mut script = Script::new(vec![ten.clone()]);
    crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    let installed = manifest(&data);
    let before = packs(&data);

    script.pages = vec![ten[..8].to_vec()];
    let err = crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap_err();
    assert!(err.to_string().contains("allow-shrink"), "{err}");
    assert_eq!(manifest(&data), installed);
    assert_eq!(packs(&data), before);

    // The refused crawl stays resumable, so the 9-record publish is a new state
    // directory over the same installed data directory.
    let state9 = dir.path().join("state9");
    script.pages = vec![ten[..9].to_vec()];
    crawl(&opts(&data, &state9), &mut script, &mut Hooks::default()).unwrap();
    let (_s, m) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 9);
    assert!(lookup(&data, &key().verifying_key(), "i08")
        .unwrap()
        .is_some());
    assert!(lookup(&data, &key().verifying_key(), "i09")
        .unwrap()
        .is_none());
    assert!(before.iter().all(|(name, bytes)| {
        let path = data.join("segments").join(name);
        path.is_file() && fs::read(path).unwrap() == *bytes
    }));

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![ten.clone()]);
    crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    script.pages = vec![ten[..8].to_vec()];
    let mut o = opts(&data, &state);
    o.allow_shrink = true;
    crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    let (_s, m) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 8);
}

#[test]
fn record_floor_covers_a_zero_count_and_ignores_a_non_empty_base() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let two = vec![item("a", 1), item("b", 2)];

    let mut below = opts(&data, &state);
    below.min_records = Some(3);
    let err = crawl(
        &below,
        &mut Script::new(vec![two.clone()]),
        &mut Hooks::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("min-records"), "{err}");
    assert!(!store::manifest_path(&data).exists());

    let mut waived = opts(&data, &dir.path().join("state-waive"));
    waived.min_records = Some(3);
    waived.allow_shrink = true;
    let err = crawl(
        &waived,
        &mut Script::new(vec![two.clone()]),
        &mut Hooks::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("min-records"), "{err}");
    assert!(!store::manifest_path(&data).exists());

    let mut met = opts(&data, &dir.path().join("state-met"));
    met.min_records = Some(3);
    let three = vec![item("a", 1), item("b", 2), item("c", 3)];
    crawl(&met, &mut Script::new(vec![three]), &mut Hooks::default()).unwrap();
    let (_s, m) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 3);

    let short = tempfile::tempdir().unwrap();
    let short_data = short.path().join("data");
    crawl(
        &opts(&short_data, &short.path().join("state")),
        &mut Script::new(vec![vec![item("only", 1)]]),
        &mut Hooks::default(),
    )
    .unwrap();
    let (_s, m) = store::read_manifest(&short_data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 1);

    let ten: Vec<_> = (0..10).map(|i| item(&format!("i{i:02}"), i)).collect();
    let base = tempfile::tempdir().unwrap();
    let base_data = base.path().join("data");
    crawl(
        &opts(&base_data, &base.path().join("state")),
        &mut Script::new(vec![ten.clone()]),
        &mut Hooks::default(),
    )
    .unwrap();
    let mut later = opts(&base_data, &base.path().join("state9"));
    later.min_records = Some(100);
    crawl(
        &later,
        &mut Script::new(vec![ten[..9].to_vec()]),
        &mut Hooks::default(),
    )
    .unwrap();
    let (_s, m) = store::read_manifest(&base_data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 9);

    let empty = tempfile::tempdir().unwrap();
    let empty_data = empty.path().join("data");
    crawl(
        &opts(&empty_data, &empty.path().join("state")),
        &mut Script::new(vec![]),
        &mut Hooks::default(),
    )
    .unwrap();
    let installed = manifest(&empty_data);
    let (_s, m) = store::read_manifest(&empty_data, &key().verifying_key()).unwrap();
    let count: u64 = m.segments.iter().map(|s| u64::from(s.record_count)).sum();
    assert_eq!(count, 0);
    let mut over_empty = opts(&empty_data, &empty.path().join("state2"));
    over_empty.min_records = Some(3);
    let err = crawl(
        &over_empty,
        &mut Script::new(vec![two]),
        &mut Hooks::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("min-records"), "{err}");
    assert_eq!(manifest(&empty_data), installed);
}

#[test]
fn pubkey_and_a_publish_print_the_serve_key() {
    let hex = public_hex(&key());
    let dir = tempfile::tempdir().unwrap();
    let key_file = dir.path().join("key");
    fs::write(&key_file, [0xA5u8; 32]).unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_index-crawler"));
    cmd.arg("pubkey")
        .arg("--signing-key")
        .arg(&key_file)
        .env_remove("INDEX_SIGNING_KEY_FILE");
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = out.stdout;
    assert_eq!(
        String::from_utf8(stdout.clone()).unwrap(),
        format!("publisher-key {hex}\n")
    );
    assert!(!stdout.windows(32).any(|w| w == [0xA5u8; 32]));
    assert_eq!(fs::read(&key_file).unwrap(), [0xA5u8; 32]);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    let mut missing = Command::new(env!("CARGO_BIN_EXE_index-crawler"));
    missing.arg("pubkey").env_remove("INDEX_SIGNING_KEY_FILE");
    let out = missing.output().unwrap();
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("publisher-key"));

    let body = serde_json::to_vec(&json!({
        "items": [item("a", 1)],
        "count": 1,
        "total": 1
    }))
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);
    let server = thread::spawn(move || {
        while !stop_server.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut sock, _)) => {
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = read_request(&mut sock);
                    let _ = write_http(&mut sock, 200, &[], &body);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(_) => break,
            }
        }
    });
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut cmd = command(
        &format!("http://127.0.0.1:{port}/scrape"),
        &data,
        &state,
        &key_file,
    );
    cmd.env_remove("INDEX_SIGNING_KEY_FILE");
    let out = cmd.output().unwrap();
    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "{stdout} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains(&format!("publisher-key {hex}\n")),
        "{stdout}"
    );
    assert!(!contains_bytes(&data, &[0xA5u8; 32]));
    assert!(!contains_bytes(&state, &[0xA5u8; 32]));
}

#[test]
fn misleading_total_still_fetches_every_page() {
    let pages = vec![
        vec![item("a", 1), item("b", 2)],
        vec![item("c", 3), item("d", 4)],
        vec![item("e", 5), item("f", 6)],
    ];
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(pages);
    script.total = 1;
    let report = crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    assert_eq!(report.records, 6);
    assert_eq!(report.pages, 3);
    for id in ["a", "b", "c", "d", "e", "f"] {
        assert!(
            lookup(&data, &key().verifying_key(), id).unwrap().is_some(),
            "{id}"
        );
    }
}

#[test]
fn refresh_upserts_and_empty_refresh_installs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![
        item_dated("a", 1, "2024-06-01"),
        item_dated("c", 3, "2024-06-01"),
    ]]);
    script.refresh = vec![vec![vec![item_dated("b", 2, "2024-07-01")]]];
    crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    let before = packs(&data);
    let mut o = opts(&data, &state);
    o.mode = Mode::Refresh;
    let report = crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    assert!(report.published);
    assert_eq!(
        lookup(&data, &key().verifying_key(), "b")
            .unwrap()
            .unwrap()
            .identifier,
        "b"
    );
    assert!(lookup(&data, &key().verifying_key(), "a")
        .unwrap()
        .is_some());
    for (name, bytes) in &before {
        assert_eq!(fs::read(data.join("segments").join(name)).unwrap(), *bytes);
    }

    script.refresh.push(vec![]);
    let installed = manifest(&data);
    let report = crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    assert!(!report.published);
    assert_eq!(manifest(&data), installed);
}

#[test]
fn refresh_without_a_watermark_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut bare = item("a", 1);
    bare.as_object_mut().unwrap().remove("oai_updatedate");
    let mut script = Script::new(vec![vec![bare]]);
    crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    let installed = manifest(&data);
    script.gets = 0;
    let mut o = opts(&data, &state);
    o.mode = Mode::Refresh;
    let err = crawl(&o, &mut script, &mut Hooks::default()).unwrap_err();
    assert!(err.to_string().contains("watermark"), "{err}");
    assert_eq!(script.gets, 0);
    assert_eq!(manifest(&data), installed);
}

#[test]
fn normalize_skips_drops_and_truncates() {
    let mut long = item("long", 4);
    long["title"] = json!("t".repeat(20_000));
    let mut fav = item("fav", 5);
    fav["collection"] = json!(["b", "a", "a", "fav-example"]);
    let mut missing = item("skip-me", 6);
    missing.as_object_mut().unwrap().remove("btih");
    // Identifiers must already be strictly ascending; order is checked before skips.
    let pages = vec![vec![fav, long, item("ok", 7), missing]];
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let report = crawl(
        &opts(&data, &state),
        &mut Script::new(pages),
        &mut Hooks::default(),
    )
    .unwrap();
    assert_eq!(report.skipped_no_btih, 1);
    assert!(lookup(&data, &key().verifying_key(), "skip-me")
        .unwrap()
        .is_none());
    let fav = lookup(&data, &key().verifying_key(), "fav")
        .unwrap()
        .unwrap();
    assert_eq!(fav.collections, vec!["a".to_string(), "b".to_string()]);
    let long = lookup(&data, &key().verifying_key(), "long")
        .unwrap()
        .unwrap();
    assert!(long.title.len() < 20_000);
    assert!(!long.title.is_empty());
    assert!(lookup(&data, &key().verifying_key(), "ok")
        .unwrap()
        .is_some());
}

#[test]
fn duplicate_identifier_is_rejected() {
    let pages = vec![vec![item("a", 1), item("a", 2)]];
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let err = crawl(
        &opts(&data, &state),
        &mut Script::new(pages),
        &mut Hooks::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("strictly ascending"), "{err}");
    assert!(!store::manifest_path(&data).exists());
}

#[test]
fn more_records_than_one_segment_do_not_overlap() {
    let pages = vec![(0..5).map(|i| item(&format!("s{i}"), i)).collect()];
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut o = opts(&data, &state);
    o.max_entries = 2;
    crawl(&o, &mut Script::new(pages), &mut Hooks::default()).unwrap();
    let (_s, m) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    assert!(m.segments.len() > 1);
    for pair in m.segments.windows(2) {
        assert!(pair[0].max_id.as_str() < pair[1].min_id.as_str());
    }
}

#[test]
fn rollup_keeps_the_base_segment() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![item_dated("a", 1, "2024-06-01")]]);
    script.refresh = vec![
        vec![vec![item_dated("b", 2, "2024-07-01")]],
        vec![vec![item_dated("c", 3, "2024-08-01")]],
    ];
    crawl(&opts(&data, &state), &mut script, &mut Hooks::default()).unwrap();
    let mut o = opts(&data, &state);
    o.mode = Mode::Refresh;
    o.rollup_after = 0;
    crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    let (_s, before) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    assert_eq!(before.segments.len(), 3);
    let base_pack = fs::read(store::pack_path(&data, before.segments[0].seq)).unwrap();
    o.mode = Mode::Rollup;
    let report = crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    assert!(report.rolled_up);
    let (_s, after) = store::read_manifest(&data, &key().verifying_key()).unwrap();
    assert_eq!(after.segments[0], before.segments[0]);
    assert!(after.segments.len() < before.segments.len());
    let old_deltas: Vec<u64> = before.segments[1..].iter().map(|s| s.seq).collect();
    assert!(after.segments.iter().all(|s| !old_deltas.contains(&s.seq)));
    assert!(after.segments[1].seq > before.segments.last().unwrap().seq);
    assert_eq!(
        fs::read(store::pack_path(&data, after.segments[0].seq)).unwrap(),
        base_pack
    );
    for id in ["a", "b", "c"] {
        assert!(
            lookup(&data, &key().verifying_key(), id).unwrap().is_some(),
            "{id}"
        );
    }
}

#[test]
fn key_bytes_are_not_copied_and_lock_scope_is_emit_only() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let entered = Arc::new((Mutex::new(false), Condvar::new()));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let mut script = Script::new(vec![vec![item("a", 1)]]);
    script.gate = Some(Gate {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let held = Arc::new(AtomicBool::new(false));
    let data_hook = data.clone();
    let held_hook = Arc::clone(&held);
    let mut hooks = Hooks {
        on_locked: Some(Box::new(move || {
            let opened = Publisher::try_open(&data_hook).unwrap();
            held_hook.store(opened.is_none(), Ordering::SeqCst);
        })),
        ..Hooks::default()
    };
    let o = opts(&data, &state);
    let signing = key();
    let handle = thread::spawn(move || {
        let mut clock = ManualClock::default();
        run(&o, &signing, &mut script, &mut clock, &mut hooks)
    });
    {
        let mut g = entered.0.lock().unwrap();
        while !*g {
            g = entered.1.wait(g).unwrap();
        }
    }
    assert!(Publisher::try_open(&data).unwrap().is_some());
    {
        let mut g = release.0.lock().unwrap();
        *g = true;
        release.1.notify_all();
    }
    handle.join().unwrap().unwrap();
    assert!(
        held.load(Ordering::SeqCst),
        "publisher lock was not held during emit"
    );
    let secret = [0xA5u8; 32];
    assert!(!contains_bytes(&data, &secret));
    assert!(!contains_bytes(&state, &secret));
    let hex = "a5".repeat(32);
    assert!(!contains_bytes(&data, hex.as_bytes()));
    assert!(!contains_bytes(&state, hex.as_bytes()));
}

#[test]
fn retries_honor_retry_after_and_backoff() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![item("a", 1)]]);
    script.prelude.push_back(Prelude::Status {
        code: 429,
        retry_after: Some(5),
    });
    let mut clock = ManualClock::default();
    crawl_clock(
        &opts(&data, &state),
        &mut script,
        &mut Hooks::default(),
        &mut clock,
    )
    .unwrap();
    assert_eq!(clock.sleeps, vec![Duration::from_secs(5)]);

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![item("a", 1)]]);
    script.prelude.push_back(Prelude::Status {
        code: 429,
        retry_after: Some(0),
    });
    let mut clock = ManualClock::default();
    crawl_clock(
        &opts(&data, &state),
        &mut script,
        &mut Hooks::default(),
        &mut clock,
    )
    .unwrap();
    assert_eq!(clock.sleeps, vec![Duration::from_secs(0)]);

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![item("a", 1)]]);
    script.prelude.push_back(Prelude::Status {
        code: 503,
        retry_after: None,
    });
    script.prelude.push_back(Prelude::Status {
        code: 500,
        retry_after: None,
    });
    let mut clock = ManualClock::default();
    crawl_clock(
        &opts(&data, &state),
        &mut script,
        &mut Hooks::default(),
        &mut clock,
    )
    .unwrap();
    assert_eq!(
        clock.sleeps,
        vec![Duration::from_secs(1), Duration::from_secs(2)]
    );

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut script = Script::new(vec![vec![item("a", 1)]]);
    script.prelude.push_back(Prelude::Boom);
    let mut clock = ManualClock::default();
    crawl_clock(
        &opts(&data, &state),
        &mut script,
        &mut Hooks::default(),
        &mut clock,
    )
    .unwrap();
    assert_eq!(clock.sleeps, vec![Duration::from_secs(1)]);
}

#[test]
fn polite_interval_and_cache_headers() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let pages = vec![vec![item("a", 1)], vec![item("b", 2)]];
    let mut script = Script::new(pages);
    let mut o = opts(&data, &state);
    o.min_interval = Duration::from_millis(50);
    let mut clock = ManualClock::default();
    crawl_clock(&o, &mut script, &mut Hooks::default(), &mut clock).unwrap();
    assert_eq!(clock.sleeps, vec![Duration::from_millis(50)]);
    assert!(script.saw_cache);
    assert_eq!(script.saw_ua, "index-crawler/0.1");
}

#[test]
fn state_directory_inside_data_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let state = data.join("state");
    let err = crawl(
        &opts(&data, &state),
        &mut Script::new(vec![vec![item("a", 1)]]),
        &mut Hooks::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("state directory"), "{err}");
}

#[test]
fn killed_process_resumes_to_the_same_packs() {
    let pages = vec![
        vec![item("a0", 1), item("a1", 2)],
        vec![item("b0", 3), item("b1", 4)],
        vec![item("c0", 5), item("c1", 6)],
    ];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let release = Arc::new(AtomicBool::new(true));
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let pair = Arc::new((Mutex::new(()), Condvar::new()));
    let server = thread::spawn({
        let release = Arc::clone(&release);
        let stop = Arc::clone(&stop);
        let seen = Arc::clone(&seen);
        let pair = Arc::clone(&pair);
        let pages = pages.clone();
        move || serve(listener, pages, release, stop, seen, pair)
    });

    let url = format!("http://127.0.0.1:{port}/scrape");
    let clean = tempfile::tempdir().unwrap();
    let data_c = clean.path().join("data");
    let state_c = clean.path().join("state");
    let key_file = clean.path().join("key");
    fs::write(&key_file, [0xA5u8; 32]).unwrap();
    let status = command(&url, &data_c, &state_c, &key_file)
        .status()
        .unwrap();
    assert!(status.success(), "clean crawl failed");

    release.store(false, Ordering::SeqCst);
    let killed = tempfile::tempdir().unwrap();
    let data = killed.path().join("data");
    let state = killed.path().join("state");
    fs::write(killed.path().join("key"), [0xA5u8; 32]).unwrap();
    let mut child = command(&url, &data, &state, &killed.path().join("key"))
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let page = state.join("pages/00000000.page");
    let start = Instant::now();
    while !page.exists() && start.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(page.exists(), "first page was not checkpointed");
    assert!(
        child.try_wait().unwrap().is_none(),
        "crawler exited before it could be killed"
    );
    child.kill().unwrap();
    let _ = child.wait();
    release.store(true, Ordering::SeqCst);
    pair.1.notify_all();
    let status = command(&url, &data, &state, &killed.path().join("key"))
        .status()
        .unwrap();
    assert!(status.success(), "resume failed");
    assert_eq!(packs(&data), packs(&data_c));
    let headers = seen.lock().unwrap().clone();
    assert!(headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("cache-control") && v == "no-cache"));
    assert!(headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("user-agent") && v == "index-crawler/0.1"));
    assert!(!contains_bytes(&data, &[0xA5u8; 32]));
    assert!(!contains_bytes(&state, &[0xA5u8; 32]));

    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(("127.0.0.1", port));
    let _ = server.join();
}

fn command(url: &str, data: &Path, state: &Path, key_file: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_index-crawler"));
    cmd.arg("full")
        .arg("--data")
        .arg(data)
        .arg("--state")
        .arg(state)
        .arg("--signing-key")
        .arg(key_file)
        .arg("--scrape-url")
        .arg(url)
        .arg("--page-size")
        .arg("2")
        .arg("--min-interval-ms")
        .arg("0")
        .arg("--chunk-size")
        .arg("16384")
        .arg("--max-entries")
        .arg("10")
        .arg("--query")
        .arg("*:*");
    cmd
}

fn serve(
    listener: TcpListener,
    pages: Vec<Vec<Value>>,
    release: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    pair: Arc<(Mutex<()>, Condvar)>,
) {
    listener.set_nonblocking(true).unwrap();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut sock, _)) => {
                let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
                if let Some((path, headers)) = read_request(&mut sock) {
                    seen.lock().unwrap().extend(headers);
                    if path.contains("cursor=") && !release.load(Ordering::SeqCst) {
                        let mut guard = pair.0.lock().unwrap();
                        while !release.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
                            guard = pair.1.wait(guard).unwrap();
                        }
                    }
                    let cursor = query_param(&format!("http://local{path}"), "cursor");
                    let index = page_index(&pages, cursor.as_deref());
                    let response = page_response(&pages, index, 1, false);
                    let _ = write_http(&mut sock, 200, &[], &response.body);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(_) => break,
        }
    }
}

fn read_request(sock: &mut TcpStream) -> Option<(String, Vec<(String, String)>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if sock.read(&mut byte).ok()? == 0 {
            break;
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") || buf.len() > 65_536 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let target = lines.next()?.split_whitespace().nth(1)?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Some((target, headers))
}

fn write_http(
    sock: &mut TcpStream,
    status: u16,
    extra: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    sock.write_all(head.as_bytes())?;
    sock.write_all(body)?;
    Ok(())
}

#[allow(dead_code)]
fn _path_buf(p: &Path) -> PathBuf {
    p.to_path_buf()
}

fn in_collection(mut v: Value, collection: &str) -> Value {
    v["collection"] = json!([collection]);
    v
}

const CANON_FIELDS: &str =
    "identifier,btih,title,item_size,mediatype,collection,oai_updatedate,publicdate,addeddate";

fn assert_fields_token(fields: &str) {
    assert!(fields.starts_with(CANON_FIELDS), "{fields}");
    let token = &fields[CANON_FIELDS.len() + 1..];
    assert_eq!(token.len(), 17, "{token}");
    assert!(
        token.starts_with('c') && token[1..].bytes().all(|b| b.is_ascii_hexdigit()),
        "{token}"
    );
}

fn assert_distinct_attempts(urls: &[String]) {
    let mut fields = Vec::new();
    for url in urls {
        let header = query_param(url, "fields").unwrap();
        assert_fields_token(&header);
        assert_eq!(query_param(url, "count").as_deref(), Some("10"), "{url}");
        fields.push(header);
    }
    let mut uniq = fields.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), fields.len(), "{fields:?}");
}

const REJECT_SLEEPS: [Duration; 7] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
    Duration::from_secs(64),
];

#[test]
fn refresh_rejects_another_querys_page() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let mut full = in_collection(item_dated("n-a", 1, "2024-06-01"), "nasa");
    full["mediatype"] = json!("movies");
    let mut script = Script::new(vec![vec![full]]);
    let mut o = opts(&data, &state);
    o.query = "collection:nasa AND mediatype:movies".to_string();
    crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    let installed = manifest(&data);
    let before = packs(&data);
    let after_full = script.seen_urls.len();

    let mut foreign = in_collection(item_dated("p-a", 2, "2010-01-01"), "prelinger");
    foreign["mediatype"] = json!("movies");
    // Each rejection is a new request. The fixture serves one page per refresh
    // round, so every attempt needs its own copy of the foreign page.
    script.refresh = vec![vec![vec![foreign]]; 8];
    o.mode = Mode::Refresh;
    let mut clock = ManualClock::default();
    let err = crawl_clock(&o, &mut script, &mut Hooks::default(), &mut clock).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(
        err.to_string().contains("page rejected after 8 attempts"),
        "{err}"
    );
    assert_eq!(clock.sleeps, REJECT_SLEEPS);
    assert_eq!(manifest(&data), installed);
    assert_eq!(packs(&data), before);
    assert!(!state.join("pages/00000000.page").exists());
    let refresh_urls = &script.seen_urls[after_full..];
    assert_eq!(refresh_urls.len(), 8);
    assert_distinct_attempts(refresh_urls);
    assert!(refresh_urls.iter().all(|url| query_param(url, "q")
        .unwrap()
        .contains("oai_updatedate:[2024-05-30 TO *]")));
}

#[test]
fn full_rejects_another_collection_and_publishes_a_matching_one() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let foreign = vec![
        in_collection(item("p-a", 1), "prelinger"),
        in_collection(item("p-b", 2), "prelinger"),
    ];
    let mut script = Script::new(vec![foreign]);
    let mut o = opts(&data, &state);
    o.query = "collection:nasa AND mediatype:movies".to_string();
    let mut clock = ManualClock::default();
    let err = crawl_clock(&o, &mut script, &mut Hooks::default(), &mut clock).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(err.to_string().contains("collection:nasa"), "{err}");
    assert_eq!(clock.sleeps, REJECT_SLEEPS);
    assert!(!store::manifest_path(&data).exists());
    assert!(!state.join("pages/00000000.page").exists());
    assert_eq!(script.seen_urls.len(), 8);
    assert_distinct_attempts(&script.seen_urls);

    let pages = vec![
        vec![
            in_collection(item("n-a", 1), "nasa"),
            in_collection(item("n-b", 2), "nasa"),
        ],
        vec![in_collection(item("n-c", 3), "nasa")],
    ];
    let state_ok = dir.path().join("state-ok");
    let mut script = Script::new(pages);
    o.state = state_ok;
    let report = crawl(&o, &mut script, &mut Hooks::default()).unwrap();
    assert!(report.published);
    assert_eq!(report.records, 3);
    for id in ["n-a", "n-b", "n-c"] {
        let hit = lookup(&data, &key().verifying_key(), id).unwrap().unwrap();
        assert_eq!(hit.collections, vec!["nasa".to_string()]);
        assert_eq!(hit.mediatype, "movies");
    }
    assert_eq!(script.seen_urls.len(), 2);
    assert_distinct_attempts(&script.seen_urls);
}

#[test]
fn mid_crawl_foreign_page_is_not_spooled() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let state = dir.path().join("state");
    let pages = vec![
        vec![
            in_collection(item("n-a", 1), "nasa"),
            in_collection(item("n-b", 2), "nasa"),
        ],
        vec![
            in_collection(item("p-c", 3), "prelinger"),
            in_collection(item("p-d", 4), "prelinger"),
        ],
    ];
    let mut script = Script::new(pages);
    let mut o = opts(&data, &state);
    o.query = "collection:nasa AND mediatype:movies".to_string();
    let mut clock = ManualClock::default();
    let err = crawl_clock(&o, &mut script, &mut Hooks::default(), &mut clock).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(err.to_string().contains("collection:nasa"), "{err}");
    assert_eq!(clock.sleeps, REJECT_SLEEPS);
    let crawl: Value =
        serde_json::from_slice(&fs::read(state.join("crawl.json")).unwrap()).unwrap();
    assert_eq!(crawl["next_page"], 1);
    assert!(state.join("pages/00000000.page").is_file());
    assert!(!state.join("pages/00000001.page").exists());
    assert!(!store::manifest_path(&data).exists());
    assert_eq!(script.seen_urls.len(), 9);
    assert_distinct_attempts(&script.seen_urls);
    let page1 = query_param(&script.seen_urls[0], "cursor");
    assert!(page1.is_none());
    assert!(script.seen_urls[1..]
        .iter()
        .all(|url| query_param(url, "cursor").is_some()));
}
