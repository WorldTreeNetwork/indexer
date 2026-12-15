use index_crawler::{
    library::{self, Hooks, Options},
    ManualClock, ScrapeRequest, ScrapeResponse, ScrapeTransport,
};
use library_format::Reader;
use serde_json::{json, Value};
use std::{collections::VecDeque, time::Duration};
struct Fake {
    bodies: VecDeque<Value>,
    urls: Vec<String>,
}
impl Fake {
    fn new(bodies: Vec<Value>) -> Self {
        Self {
            bodies: bodies
                .into_iter()
                .map(|mut page| {
                    page["count"] = json!(page["items"].as_array().unwrap().len());
                    page
                })
                .collect(),
            urls: vec![],
        }
    }
}
impl ScrapeTransport for Fake {
    fn get(&mut self, r: &ScrapeRequest) -> anyhow::Result<ScrapeResponse> {
        self.urls.push(r.url.into());
        Ok(ScrapeResponse {
            status: 200,
            headers: vec![],
            body: serde_json::to_vec(&self.bodies.pop_front().expect("unexpected fetch"))?,
        })
    }
}
fn item(id: &str) -> Value {
    json!({"identifier":id,"btih":"1111111111111111111111111111111111111111","creator":"Old","language":"English","date":"1979-01-01","description":"<p>hello &amp; world</p><script>bad</script>"})
}
fn opts(dir: &std::path::Path) -> Options {
    let mut o = Options::new(dir.into());
    o.min_interval = Duration::ZERO;
    o.prose = true;
    o
}
fn run(o: &Options, pages: Vec<Value>) -> library_format::Head {
    library::run(
        o,
        &mut Fake::new(pages),
        &mut ManualClock::default(),
        &Hooks::default(),
    )
    .unwrap()
}
fn rows(p: &std::path::Path) -> Vec<library_format::Row> {
    let mut r = Reader::open(p).unwrap();
    let mut v = vec![];
    while let Some(row) = r.next_row().unwrap() {
        v.push(row);
    }
    v
}
#[test]
fn checkpoint_resume_and_seal_crash_boundaries() {
    let clean = tempfile::tempdir().unwrap();
    let resumed = tempfile::tempdir().unwrap();
    let first = json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")});
    let last = json!({"items":[item("b")]});
    run(&opts(clean.path()), vec![first.clone(), last.clone()]);
    let o = opts(resumed.path());
    let mut t = Fake::new(vec![first]);
    assert!(library::run(
        &o,
        &mut t,
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Hooks::default()
        }
    )
    .is_err());
    assert!(!resumed.path().join("library.json").exists());
    let mut changed = o.clone();
    changed.query = "collection:other".into();
    assert!(library::run(
        &changed,
        &mut Fake::new(vec![]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .is_err());
    let mut t = Fake::new(vec![last]);
    assert!(library::run(
        &o,
        &mut t,
        &mut ManualClock::default(),
        &Hooks {
            stop_before_head: true,
            ..Hooks::default()
        }
    )
    .is_err());
    assert!(library::run(
        &o,
        &mut Fake::new(vec![]),
        &mut ManualClock::default(),
        &Hooks {
            stop_after_head: true,
            ..Hooks::default()
        }
    )
    .is_err());
    let head = run(&o, vec![]);
    assert_eq!(head.generation, 1);
    assert_eq!(rows(clean.path()), rows(resumed.path()));
    assert_eq!(
        std::fs::read_dir(resumed.path().join("snapshots"))
            .unwrap()
            .count(),
        1
    );
}
#[test]
fn rejected_page_changes_tokens_and_keeps_checkpoint() {
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let first = json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")});
    let mut bodies = vec![first.clone()];
    bodies.extend(vec![first; 8]);
    let mut t = Fake::new(bodies);
    assert!(
        library::run(&o, &mut t, &mut ManualClock::default(), &Hooks::default())
            .unwrap_err()
            .to_string()
            .contains("eight")
    );
    let tokens: std::collections::HashSet<_> = t.urls[1..]
        .iter()
        .map(|u| index_crawler::scrape::query_param(u, "fields").unwrap())
        .collect();
    assert_eq!(tokens.len(), 8);
    assert_eq!(
        std::fs::read_dir(d.path().join("pages")).unwrap().count(),
        1
    );
    assert!(!d.path().join("library.json").exists());
}
#[test]
fn whole_rows_clear_future_times_reused_ids_and_bind() {
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let mut a = item("a");
    a["oai_updatedate"] = json!("9999-01-01");
    run(&o, vec![json!({"items":[a]})]);
    let mut new = item("a");
    new.as_object_mut().unwrap().remove("creator");
    new["btih"] = json!("2222222222222222222222222222222222222222");
    run(&o, vec![json!({"items":[new]})]);
    let r = rows(d.path()).remove(0);
    assert!(!r.creator.present);
    assert!(!r.binds("a", &[0x11; 20]));
    assert!(r.binds("a", &[0x22; 20]));
    assert!(!r.binds("other", &[0x22; 20]));
}
#[test]
fn shrink_override_reuses_fetch_and_replace_changes_lineage() {
    let d = tempfile::tempdir().unwrap();
    let mut o = opts(d.path());
    let h = run(&o, vec![json!({"items":[item("a"),item("b")]})]);
    assert!(library::run(
        &o,
        &mut Fake::new(vec![json!({"items":[item("a")]})]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .unwrap_err()
    .to_string()
    .contains("shrink"));
    assert_eq!(Reader::open(d.path()).unwrap().head, h);
    o.allow_shrink = true;
    assert_eq!(run(&o, vec![]).rows, 1);
    o.prose = false;
    assert!(library::run(
        &o,
        &mut Fake::new(vec![]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .is_err());
    o.replace = true;
    let next = run(&o, vec![json!({"items":[item("a")]})]);
    assert_ne!(h.lineage, next.lineage);
    assert_eq!(next.generation, 3);
    assert!(!rows(d.path())[0].description.requested);
}
#[test]
fn bounds_malformed_optional_fields_and_corruption() {
    let d = tempfile::tempdir().unwrap();
    let mut o = opts(d.path());
    let mut a = item("a");
    a["description"] = json!("é".repeat(5000));
    let mut b = item("b");
    b.as_object_mut().unwrap().remove("description");
    b["creator"] = json!(42);
    let h = run(&o, vec![json!({"items":[a,b,json!({"identifier":"c"})]})]);
    assert_eq!(h.rows, 2);
    assert_eq!(h.counters.skipped_btih, 1);
    let r = rows(d.path());
    assert!(r[0].description.clipped);
    assert_eq!(r[0].description.values[0].len(), 4096);
    assert!(!r[1].description.present);
    assert!(r[1].creator.malformed);
    let p = d.path().join("snapshots").join(h.file);
    let mut bytes = std::fs::read(&p).unwrap();
    let n = bytes.len();
    bytes[n - 3] ^= 1;
    std::fs::write(&p, bytes).unwrap();
    assert!(Reader::open(d.path()).is_err());
    o.library = tempfile::tempdir().unwrap().keep();
    o.response_limit = 10;
    let mut t = Fake::new(vec![json!({"items":[item("a")]})]);
    assert!(
        library::run(&o, &mut t, &mut ManualClock::default(), &Hooks::default())
            .unwrap_err()
            .to_string()
            .contains("smaller --page-size")
    );
    assert_eq!(t.urls.len(), 1);
}
#[test]
fn foreign_page_never_spooled() {
    let d = tempfile::tempdir().unwrap();
    let mut o = opts(d.path());
    o.query = "collection:wanted".into();
    let mut t = Fake::new(vec![json!({"items":[item("a")]}); 8]);
    assert!(library::run(&o, &mut t, &mut ManualClock::default(), &Hooks::default()).is_err());
    assert_eq!(
        std::fs::read_dir(d.path().join("pages")).unwrap().count(),
        0
    );
}
#[test]
fn signed_crawl_requests_and_files_ignore_failed_library() {
    fn canonical(root: &std::path::Path) -> (Vec<String>, Vec<(String, Vec<u8>)>) {
        let o = index_crawler::Options {
            data: root.join("data"),
            state: root.join("state"),
            min_interval: Duration::ZERO,
            page_size: 10,
            chunk_size: 16384,
            max_entries: 100,
            ..Default::default()
        };
        let mut t = Fake::new(vec![json!({"items":[item("a")]})]);
        index_crawler::run(
            &o,
            &index_format::SigningKey::from_bytes(&[0xa5; 32]),
            &mut t,
            &mut ManualClock::default(),
            &mut index_crawler::Hooks::default(),
        )
        .unwrap();
        fn files(dir: &std::path::Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let name = format!("{prefix}/{}", e.file_name().to_string_lossy());
                if e.path().is_dir() {
                    files(&e.path(), &name, out);
                } else {
                    out.push((name, std::fs::read(e.path()).unwrap()));
                }
            }
        }
        let mut out = vec![];
        files(&o.data, "", &mut out);
        out.sort_by(|a, b| a.0.cmp(&b.0));
        (t.urls, out)
    }
    let clean = tempfile::tempdir().unwrap();
    let failed = tempfile::tempdir().unwrap();
    let o = opts(&failed.path().join("library"));
    let mut t = Fake::new(vec![
        json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")}),
    ]);
    assert!(library::run(
        &o,
        &mut t,
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    assert!(!failed.path().join("data").exists());
    assert!(!failed.path().join("state").exists());
    assert_eq!(canonical(clean.path()), canonical(failed.path()));
}
#[test]
fn writer_lock_and_corrupt_checkpoint_fail_closed() {
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(d.path().join("writer.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    assert!(library::run(
        &o,
        &mut Fake::new(vec![]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .unwrap_err()
    .to_string()
    .contains("locked"));
    drop(lock);
    std::fs::write(d.path().join("sweep.json"), b"broken").unwrap();
    assert!(library::run(
        &o,
        &mut Fake::new(vec![]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .is_err());
}
#[test]
fn bounded_transport_reads_only_one_oversize_response() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/scrape", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0u8; 4096];
        let _ = s.read(&mut b);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n")
            .unwrap();
        let _ = s.write_all(&[b'x'; 1000]);
    });
    let d = tempfile::tempdir().unwrap();
    let mut o = opts(d.path());
    o.scrape_url = url;
    o.response_limit = 32;
    let mut t = library::Transport::new(32).unwrap();
    let e = library::run(&o, &mut t, &mut ManualClock::default(), &Hooks::default()).unwrap_err();
    assert!(e.to_string().contains("smaller --page-size"));
    thread.join().unwrap();
}
#[test]
fn http_retries_repeat_url_and_honor_headers() {
    struct Retry {
        urls: Vec<String>,
    }
    impl ScrapeTransport for Retry {
        fn get(&mut self, r: &ScrapeRequest) -> anyhow::Result<ScrapeResponse> {
            self.urls.push(r.url.into());
            Ok(if self.urls.len() == 1 {
                ScrapeResponse {
                    status: 429,
                    headers: vec![("Retry-After".into(), "3".into())],
                    body: vec![],
                }
            } else {
                ScrapeResponse {
                    status: 200,
                    headers: vec![],
                    body: serde_json::to_vec(&json!({"items":[],"count":0,"total":999999}))
                        .unwrap(),
                }
            })
        }
    }
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let mut t = Retry { urls: vec![] };
    let mut clock = ManualClock::default();
    let h = library::run(&o, &mut t, &mut clock, &Hooks::default()).unwrap();
    assert_eq!(h.rows, 0);
    assert_eq!(t.urls[0], t.urls[1]);
    assert!(clock.sleeps.contains(&Duration::from_secs(3)));
}
#[test]
fn smaller_page_resume_discards_uncommitted_tail_and_detects_spool_damage() {
    let d = tempfile::tempdir().unwrap();
    let mut o = opts(d.path());
    o.page_size = 2;
    let first = json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")});
    assert!(library::run(
        &o,
        &mut Fake::new(vec![first]),
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    std::fs::write(d.path().join("pages/00000001.json.zst"), b"uncommitted").unwrap();
    o.page_size = 1;
    let h = run(&o, vec![json!({"items":[item("b")]})]);
    assert_eq!(h.rows, 2);
    // A checkpointed page is protected by the chain, even if edited into valid JSON.
    let mut t = Fake::new(vec![
        json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")}),
    ]);
    assert!(library::run(
        &o,
        &mut t,
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    let p = d.path().join("pages/00000000.json.zst");
    let plain = String::from_utf8(zstd::decode_all(std::fs::File::open(&p).unwrap()).unwrap())
        .unwrap()
        .replace("Old", "New");
    std::fs::write(p, zstd::encode_all(plain.as_bytes(), 3).unwrap()).unwrap();
    assert!(library::run(
        &o,
        &mut Fake::new(vec![json!({"items":[item("b")]})]),
        &mut ManualClock::default(),
        &Hooks::default()
    )
    .unwrap_err()
    .to_string()
    .contains("checksum"));
    assert_eq!(Reader::open(d.path()).unwrap().head, h);
}
#[test]
fn library_cli_uses_no_signing_key_and_acquires_from_local_server() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/scrape", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0u8; 8192];
        let n = s.read(&mut b).unwrap();
        let request = String::from_utf8_lossy(&b[..n]).into_owned();
        let body = serde_json::to_vec(&json!({"items":[item("a")],"count":1})).unwrap();
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        s.write_all(&body).unwrap();
        request
    });
    let d = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_index-crawler"))
        .args(["library", "--library"])
        .arg(d.path())
        .args(["--scrape-url", &url, "--min-interval-ms", "0", "--prose"])
        .env_remove("INDEX_SIGNING_KEY_FILE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("publisher-key"));
    assert_eq!(rows(d.path())[0].description.values, vec!["hello & world"]);
    let request = thread.join().unwrap();
    assert!(request.contains("description"));
    assert!(!request.contains("item_size"));
}
#[test]
fn seals_compressed_version_two_and_refuses_older_checkpoint() {
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let first = json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")});
    assert!(library::run(
        &o,
        &mut Fake::new(vec![first.clone()]),
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    // The spooled page is a zstd stream, not JSON text.
    let page = std::fs::read(d.path().join("pages/00000000.json.zst")).unwrap();
    assert_eq!(page[..4], [0x28, 0xb5, 0x2f, 0xfd]);
    let h = run(&o, vec![json!({"items":[item("b")]})]);
    assert_eq!((h.version, h.rows), (2, 2));
    assert!(h.file.ends_with(".jsonl.zst"));
    let stored = std::fs::read(d.path().join("snapshots").join(&h.file)).unwrap();
    assert_eq!(stored.len() as u64, h.bytes);
    assert_eq!(stored[..4], [0x28, 0xb5, 0x2f, 0xfd]);
    assert_eq!(Reader::open(d.path()).unwrap().head, h);

    // A checkpoint from the uncompressed format is refused before any request.
    let old = tempfile::tempdir().unwrap();
    let o = opts(old.path());
    assert!(library::run(
        &o,
        &mut Fake::new(vec![first]),
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    // Give it the uncompressed page the version 1 crawler spooled.
    let packed = old.path().join("pages/00000000.json.zst");
    let plain_page = old.path().join("pages/00000000.json");
    std::fs::write(
        &plain_page,
        zstd::decode_all(std::fs::File::open(&packed).unwrap()).unwrap(),
    )
    .unwrap();
    std::fs::remove_file(&packed).unwrap();
    let page_before = std::fs::read(&plain_page).unwrap();
    let path = old.path().join("sweep.json");
    let mut sweep: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    sweep["version"] = json!(1);
    let before = serde_json::to_vec(&sweep).unwrap();
    std::fs::write(&path, &before).unwrap();
    let mut t = Fake::new(vec![json!({"items":[item("b")]})]);
    let error = library::run(&o, &mut t, &mut ManualClock::default(), &Hooks::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("clean directory"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(t.urls.is_empty(), "refused before any request");
    assert_eq!(std::fs::read(&plain_page).unwrap(), page_before);
    assert!(!packed.exists());
    assert!(!old.path().join("library.json").exists());
}
#[test]
fn seal_bounds_decoded_spool_pages() {
    let d = tempfile::tempdir().unwrap();
    let o = opts(d.path());
    let first = json!({"items":[item("a")],"cursor":index_crawler::scrape::encode_cursor("a")});
    assert!(library::run(
        &o,
        &mut Fake::new(vec![first]),
        &mut ManualClock::default(),
        &Hooks {
            stop_after_pages: Some(1),
            ..Default::default()
        }
    )
    .is_err());
    // A few kilobytes on disk that decode to one byte past the 128 MiB spool bound.
    let bomb = zstd::encode_all(&vec![b' '; 128 * 1024 * 1024 + 1][..], 3).unwrap();
    assert!(bomb.len() < 64 * 1024);
    std::fs::write(d.path().join("pages/00000000.json.zst"), bomb).unwrap();
    let error = library::run(
        &o,
        &mut Fake::new(vec![json!({"items":[item("b")]})]),
        &mut ManualClock::default(),
        &Hooks::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("oversize"), "{error}");
    assert!(!d.path().join("library.json").exists());
}
#[test]
fn library_cli_keeps_the_head_and_names_the_retry_when_the_door_is_down() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/scrape", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0u8; 8192];
        let _ = s.read(&mut b).unwrap();
        let body = serde_json::to_vec(&json!({"items":[item("a")],"count":1})).unwrap();
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        s.write_all(&body).unwrap();
    });
    // A port nothing listens on: bind, read the address, close.
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let d = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_index-crawler"))
        .args(["library", "--library"])
        .arg(d.path())
        .args(["--scrape-url", &url, "--min-interval-ms", "0"])
        .args(["--blob-door", &dead])
        .output()
        .unwrap();
    thread.join().unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(!output.status.success());
    assert!(out.contains("library generation 1: 1 rows"), "{out}");
    assert!(err.contains("library-archive"), "{err}");
    assert!(!out.contains("library bundle"));
    assert_eq!(rows(d.path()).len(), 1);
    assert!(!d.path().join("archive.json").exists());
}
