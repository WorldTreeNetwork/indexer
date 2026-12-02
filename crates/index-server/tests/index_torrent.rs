//! The index torrent, its magnet, and the webseed. aria2c is the stock client.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::*;
use index_format::{torrent_layout, SignedManifest, MANIFEST_PATH};
use index_server::testing::{test_key, Fixture};
use index_server::{start, Config, ReloadOutcome, RunningServer};
use reqwest::header;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn require_aria2c() {
    let ok = Command::new("aria2c")
        .arg("--version")
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("1.37.0"))
        .unwrap_or(false);
    if !ok {
        panic!("SKIP serve-index-torrent: aria2c is not on PATH");
    }
}

async fn boot(edit: impl FnOnce(&mut Config)) -> (tempfile::TempDir, Fixture, RunningServer) {
    let dir = tempfile::tempdir().unwrap();
    let records = vec![record("alpha", 1, "Alpha"), record("bravo", 2, "Bravo")];
    let fixture = Fixture::create(dir.path(), test_key(3), CS, 1000, live(records)).unwrap();
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&fixture.dir, fixture.public_key())
    };
    edit(&mut cfg);
    let server = start(cfg).await.unwrap();
    (dir, fixture, server)
}

async fn wait_torrent(server: &RunningServer, sequence: &str) -> (Vec<u8>, String) {
    let c = client();
    for _ in 0..100 {
        let r = c.get(url(server, "/index.torrent")).send().await.unwrap();
        if r.status() == reqwest::StatusCode::OK {
            assert_eq!(
                r.headers()[header::CONTENT_TYPE],
                "application/x-bittorrent"
            );
            assert_eq!(r.headers()["x-manifest-sequence"], sequence);
            assert!(r.headers().get(header::ETAG).is_some());
            let body = r.bytes().await.unwrap().to_vec();
            let magnet = c.get(url(server, "/index.magnet")).send().await.unwrap();
            assert_eq!(magnet.status(), 200);
            assert_eq!(
                magnet.headers()[header::CONTENT_TYPE],
                "text/plain; charset=utf-8"
            );
            assert_eq!(magnet.headers()["x-manifest-sequence"], sequence);
            let text = magnet.text().await.unwrap();
            return (body, text);
        }
        assert_eq!(r.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(r.headers()[header::RETRY_AFTER], "1");
        assert!(r.headers().get(header::ETAG).is_none());
        assert!(r.bytes().await.unwrap().is_empty());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("index torrent was not published");
}

fn enc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("%{b:02X}")).collect()
}

async fn announce(server: &RunningServer, hash: &[u8; 20]) -> Vec<u8> {
    let path = format!(
        "/announce?info_hash={}&peer_id={}&port=6881&uploaded=0&downloaded=0&left=1&event=started",
        enc(hash),
        enc(&[9u8; 20])
    );
    client()
        .get(url(server, &path))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap()
        .to_vec()
}

struct V<'a> {
    raw: &'a [u8],
    node: Node<'a>,
}

enum Node<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<V<'a>>),
    Dict(Vec<(&'a [u8], V<'a>)>),
}

fn parse(buf: &[u8]) -> V<'_> {
    let mut i = 0;
    let v = val(buf, &mut i);
    assert_eq!(i, buf.len(), "trailing bencode");
    v
}

fn val<'a>(buf: &'a [u8], i: &mut usize) -> V<'a> {
    let start = *i;
    let node = match buf[*i] {
        b'i' => {
            *i += 1;
            let s = *i;
            if buf[*i] == b'-' {
                *i += 1;
            }
            while buf[*i] != b'e' {
                *i += 1;
            }
            let n = std::str::from_utf8(&buf[s..*i]).unwrap().parse().unwrap();
            *i += 1;
            Node::Int(n)
        }
        b'l' => {
            *i += 1;
            let mut items = Vec::new();
            while buf[*i] != b'e' {
                items.push(val(buf, i));
            }
            *i += 1;
            Node::List(items)
        }
        b'd' => {
            *i += 1;
            let mut items = Vec::new();
            while buf[*i] != b'e' {
                let key = bytes_now(buf, i);
                items.push((key, val(buf, i)));
            }
            *i += 1;
            Node::Dict(items)
        }
        b'0'..=b'9' => Node::Bytes(bytes_now(buf, i)),
        other => panic!("bad bencode {other}"),
    };
    V {
        raw: &buf[start..*i],
        node,
    }
}

fn bytes_now<'a>(buf: &'a [u8], i: &mut usize) -> &'a [u8] {
    let mut n = 0usize;
    while buf[*i] != b':' {
        n = n * 10 + usize::from(buf[*i] - b'0');
        *i += 1;
    }
    *i += 1;
    let s = &buf[*i..*i + n];
    *i += n;
    s
}

fn dict<'a>(v: &'a V<'a>) -> &'a [(&'a [u8], V<'a>)] {
    match &v.node {
        Node::Dict(d) => d,
        _ => panic!("not a dict"),
    }
}

fn get<'a>(v: &'a V<'a>, key: &[u8]) -> &'a V<'a> {
    maybe(v, key).unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(key)))
}

fn maybe<'a>(v: &'a V<'a>, key: &[u8]) -> Option<&'a V<'a>> {
    dict(v)
        .iter()
        .find_map(|(k, child)| (*k == key).then_some(child))
}

fn as_bytes<'a>(v: &'a V<'a>) -> &'a [u8] {
    match &v.node {
        Node::Bytes(b) => b,
        _ => panic!("not bytes"),
    }
}

fn as_int(v: &V<'_>) -> i64 {
    match v.node {
        Node::Int(n) => n,
        _ => panic!("not an int"),
    }
}

fn as_list<'a>(v: &'a V<'a>) -> &'a [V<'a>] {
    match &v.node {
        Node::List(xs) => xs,
        _ => panic!("not a list"),
    }
}

fn file_path(v: &V<'_>) -> String {
    as_list(get(v, b"path"))
        .iter()
        .map(as_bytes)
        .map(|b| std::str::from_utf8(b).unwrap())
        .collect::<Vec<_>>()
        .join("/")
}

fn has(body: &[u8], needle: &[u8]) -> bool {
    body.windows(needle.len()).any(|w| w == needle)
}

fn infohash_of(meta: &[u8]) -> [u8; 20] {
    let top = parse(meta);
    index_format::chunk::sha1(get(&top, b"info").raw)
}

struct Shown {
    infohash: String,
    piece: u64,
    text: String,
}

fn show_files(torrent: &Path) -> Shown {
    let out = Command::new("aria2c")
        .args(["--show-files=true", "-S"])
        .arg(torrent)
        .output()
        .unwrap();
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "aria2c -S failed\n{text}");
    Shown {
        infohash: info_hash_line(&text),
        piece: piece_length_line(&text),
        text,
    }
}

fn info_hash_line(text: &str) -> String {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("info hash") || lower.contains("infohash") {
            if let Some(h) = hex40(line) {
                return h;
            }
        }
    }
    panic!("no info hash in aria2c output:\n{text}");
}

fn hex40(line: &str) -> Option<String> {
    let mut cur = String::new();
    for c in line.chars() {
        if c.is_ascii_hexdigit() {
            cur.push(c.to_ascii_lowercase());
            if cur.len() == 40 {
                return Some(cur);
            }
        } else {
            cur.clear();
        }
    }
    None
}

fn piece_length_line(text: &str) -> u64 {
    for line in text.lines() {
        if line.to_ascii_lowercase().contains("piece") {
            if let Some(n) = size_in(line) {
                return n;
            }
        }
    }
    panic!("no piece length in aria2c output:\n{text}");
}

fn size_in(line: &str) -> Option<u64> {
    let lower = line.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let n: u64 = std::str::from_utf8(&bytes[start..i])
                .unwrap()
                .parse()
                .ok()?;
            let rest = lower[i..].trim_start();
            if rest.starts_with("kib") {
                return Some(n * 1024);
            }
            if rest.starts_with("mib") {
                return Some(n * 1024 * 1024);
            }
            if !rest.starts_with("gib") {
                return Some(n);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn assert_listed(text: &str, path: &str, len: u64) {
    let lines: Vec<&str> = text.lines().collect();
    let idx = lines
        .iter()
        .position(|l| l.contains(path))
        .unwrap_or_else(|| {
            panic!("aria2c file list has no {path}\n{text}");
        });
    let window = lines[idx..]
        .iter()
        .take(4)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let ok = window.contains(&len.to_string())
        || (len.is_multiple_of(1024)
            && window
                .to_ascii_lowercase()
                .contains(&format!("{}kib", len / 1024)))
        || (len.is_multiple_of(1024 * 1024)
            && window
                .to_ascii_lowercase()
                .contains(&format!("{}mib", len / (1024 * 1024))));
    assert!(ok, "length {len} not listed with {path}:\n{window}\n{text}");
}

const ARIA_FLAGS: &[&str] = &[
    "--seed-time=0",
    "--bt-exclude-tracker=*",
    "--enable-dht=false",
    "--enable-dht6=false",
    "--bt-enable-lpd=false",
    "--enable-peer-exchange=false",
    "--bt-stop-timeout=60",
    "--summary-interval=0",
    "--allow-overwrite=true",
    "--file-allocation=none",
    "--bt-hash-check-seed=false",
    "--console-log-level=warn",
];

#[tokio::test(flavor = "multi_thread")]
async fn aria2c_completes_from_the_webseed() {
    require_aria2c();
    let (_dir, fixture, server) = boot(|cfg| {
        cfg.index_torrent.webseed_from_bind = true;
        cfg.tracker.announce_urls = vec!["http://tracker.example/announce".into()];
    })
    .await;
    let (meta, magnet) = wait_torrent(&server, "1").await;
    let top = parse(&meta);
    assert!(maybe(&top, b"meta version").is_none());
    assert!(maybe(&top, b"file tree").is_none());
    assert!(maybe(&top, b"piece layers").is_none());
    let info = get(&top, b"info");
    assert_eq!(
        dict(info).iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        vec![
            &b"files"[..],
            &b"name"[..],
            &b"piece length"[..],
            &b"pieces"[..]
        ]
    );
    let hash = index_format::chunk::sha1(info.raw);
    let hash_hex = hex_bytes(&hash);
    assert!(magnet.starts_with(&format!("magnet:?xt=urn:btih:{hash_hex}&")));
    assert!(magnet.ends_with('\n'));
    assert_eq!(magnet.matches('\n').count(), 1);
    assert!(magnet.contains("&tr=http%3A%2F%2Ftracker.example%2Fannounce"));
    assert!(magnet.contains("&ws="));
    assert_eq!(
        as_bytes(get(&top, b"announce")),
        b"http://tracker.example/announce"
    );
    let urls = as_list(get(&top, b"url-list"));
    assert_eq!(urls.len(), 1);
    let webseed = std::str::from_utf8(as_bytes(&urls[0])).unwrap();
    assert!(webseed.ends_with("/webseed/"), "{webseed}");

    let piece = as_int(get(info, b"piece length")) as u64;
    assert_eq!(piece, u64::from(fixture.manifest.chunk_size));
    let signed = fixture.signed.to_bytes();
    assert!(
        !signed.len().is_multiple_of(piece as usize),
        "fixture should exercise the short tail"
    );
    let layout = torrent_layout(&fixture.manifest);
    let files = as_list(get(info, b"files"));
    assert_eq!(files.len(), layout.len() + 1);
    for (got, expect) in files.iter().zip(&layout) {
        assert_eq!(file_path(got), expect.path);
        assert_eq!(as_int(get(got, b"length")) as u64, expect.length);
    }
    let manifest_file = files.last().unwrap();
    assert_eq!(file_path(manifest_file), MANIFEST_PATH);
    assert_eq!(
        as_int(get(manifest_file, b"length")) as u64,
        signed.len() as u64
    );
    let mut expect_pieces = Vec::new();
    for f in &layout {
        expect_pieces.extend_from_slice(&f.sha1);
    }
    for slice in signed.chunks(piece as usize) {
        expect_pieces.extend_from_slice(&index_format::chunk::sha1(slice));
    }
    assert_eq!(as_bytes(get(info, b"pieces")), expect_pieces.as_slice());

    let tmp = tempfile::tempdir().unwrap();
    let torrent = tmp.path().join("index.torrent");
    std::fs::write(&torrent, &meta).unwrap();
    let shown = show_files(&torrent);
    assert_eq!(shown.infohash, hash_hex, "{}", shown.text);
    assert_eq!(shown.piece, piece, "{}", shown.text);
    for f in &layout {
        assert_listed(&shown.text, &f.path, f.length);
    }
    assert_listed(&shown.text, MANIFEST_PATH, signed.len() as u64);

    let dest = tempfile::tempdir().unwrap();
    let mut args = vec!["--dir", dest.path().to_str().unwrap()];
    args.extend(ARIA_FLAGS);
    args.push("-T");
    args.push(torrent.to_str().unwrap());
    assert!(!args.iter().any(|a| a.contains("bt-max-peers")));
    let out = Command::new("aria2c").args(&args).output().unwrap();
    let log = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "aria2c failed\n{log}");

    let root = find_one(dest.path(), MANIFEST_PATH);
    let got_manifest = std::fs::read(&root).unwrap();
    assert_eq!(got_manifest, signed);
    let dir = root.parent().unwrap();
    let snap = server.state().current();
    for f in &layout {
        let (seq, index) = parse_layout(&f.path);
        let handle = snap.chunk_at(seq, index).unwrap();
        let expect = tokio::task::spawn_blocking(move || handle.verified_bytes())
            .await
            .unwrap()
            .unwrap();
        let got = std::fs::read(dir.join(&f.path)).unwrap();
        assert_eq!(got, expect.as_ref(), "{}", f.path);
    }
    server.shutdown().await.unwrap();
}

fn parse_layout(path: &str) -> (u64, usize) {
    let (s, c) = path.split_once('/').unwrap();
    (s[1..].parse().unwrap(), c[1..].parse().unwrap())
}

fn find_one(dir: &Path, name: &str) -> std::path::PathBuf {
    let mut hits = Vec::new();
    fn walk(dir: &Path, name: &str, hits: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, name, hits);
            } else if path.file_name().unwrap() == name {
                hits.push(path);
            }
        }
    }
    walk(dir, name, &mut hits);
    assert_eq!(hits.len(), 1, "{hits:?} under {}", dir.display());
    hits.remove(0)
}

fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn routes_etag_range_and_names() {
    let (_dir, fixture, server) = boot(|cfg| cfg.index_torrent.webseed_from_bind = true).await;
    let (meta, magnet) = wait_torrent(&server, "1").await;
    let top = parse(&meta);
    let name = std::str::from_utf8(as_bytes(get(get(&top, b"info"), b"name"))).unwrap();
    assert!(magnet.contains(&format!("&dn={name}&")) || magnet.contains(&format!("&dn={name}\n")));
    let etag = format!(
        "\"{}\"",
        fixture
            .signed
            .id()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let c = client();
    let r = c
        .get(url(&server, "/index.torrent"))
        .header(header::IF_NONE_MATCH, &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::NOT_MODIFIED);
    assert_eq!(r.headers()[header::ETAG], etag);
    assert_eq!(r.headers()["x-manifest-sequence"], "1");
    assert!(r.bytes().await.unwrap().is_empty());
    let r = c.head(url(&server, "/index.magnet")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );

    let layout = torrent_layout(&fixture.manifest);
    let first = &layout[0];
    let path = url(&server, &format!("/webseed/{name}/{}", first.path));
    let full = c.get(&path).send().await.unwrap();
    assert_eq!(full.status(), 200);
    assert_eq!(full.headers()[header::ACCEPT_RANGES], "bytes");
    let full = full.bytes().await.unwrap();
    let part = c
        .get(&path)
        .header(header::RANGE, "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes().await.unwrap().as_ref(), &full[..4]);
    let via_root = c
        .get(url(
            &server,
            &format!("/chunks/{}", first.pieces_root.to_hex()),
        ))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(full, via_root);

    let man = c
        .get(url(&server, &format!("/webseed/{name}/%7Emanifest.ixsm")))
        .send()
        .await
        .unwrap();
    assert_eq!(man.status(), 200);
    let man_etag = man.headers()[header::ETAG].to_str().unwrap().to_string();
    assert_eq!(man_etag, etag);
    assert_eq!(man.bytes().await.unwrap(), fixture.signed.to_bytes());
    let stale = c
        .get(url(
            &server,
            "/webseed/index-OLD/s00000000000000000001/c0000000000",
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 404);
    let body = stale.text().await.unwrap();
    assert_eq!(body, "{\"error\":\"not in the current index torrent\"}");
    assert_ne!(body.as_bytes(), full.as_ref());

    let hash = infohash_of(&meta);
    let peers = announce(&server, &hash).await;
    assert!(
        !has(&peers, b"unregistered torrent"),
        "{}",
        String::from_utf8_lossy(&peers)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reload_swaps_the_registered_infohash() {
    let dir = tempfile::tempdir().unwrap();
    let mut fixture = Fixture::create(
        dir.path(),
        test_key(5),
        CS,
        1000,
        live(vec![record("alpha", 1, "Alpha")]),
    )
    .unwrap();
    let server = start(Config {
        reload_interval: None,
        reload_on_sighup: false,
        index_torrent: index_server::index_torrent::IndexTorrentConfig {
            webseed_from_bind: true,
            ..Default::default()
        },
        ..Config::new(&fixture.dir, fixture.public_key())
    })
    .await
    .unwrap();
    let (meta, _) = wait_torrent(&server, "1").await;
    let old_hash = infohash_of(&meta);
    let old_name = std::str::from_utf8(as_bytes(get(get(&parse(&meta), b"info"), b"name")))
        .unwrap()
        .to_string();
    let peers = announce(&server, &old_hash).await;
    assert!(!has(&peers, b"unregistered torrent"));

    fixture
        .append_delta(live(vec![record("bravo", 2, "Bravo")]))
        .unwrap();
    assert!(matches!(
        server.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    ));
    let (meta, _) = wait_torrent(&server, "2").await;
    let new_hash = infohash_of(&meta);
    assert_ne!(old_hash, new_hash);
    let gone = announce(&server, &old_hash).await;
    assert!(
        has(&gone, b"unregistered torrent"),
        "{}",
        String::from_utf8_lossy(&gone)
    );
    let kept = announce(&server, &new_hash).await;
    assert!(!has(&kept, b"unregistered torrent"));
    let stale = client()
        .get(url(&server, &format!("/webseed/{old_name}/~manifest.ixsm")))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 404);
    let signed =
        SignedManifest::from_bytes(std::fs::read(dir.path().join("manifest.ixsm")).unwrap())
            .unwrap();
    let new_name = format!(
        "index-{}",
        signed
            .id()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let fresh = client()
        .get(url(&server, &format!("/webseed/{new_name}/~manifest.ixsm")))
        .send()
        .await
        .unwrap();
    assert_eq!(fresh.status(), 200);
    assert_eq!(fresh.bytes().await.unwrap(), signed.to_bytes());
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn cap_full_still_serves_the_torrent() {
    let (_dir, _fixture, server) = boot(|cfg| cfg.tracker.max_extra = 0).await;
    let (meta, _) = wait_torrent(&server, "1").await;
    let hash = infohash_of(&meta);
    let body = announce(&server, &hash).await;
    assert!(
        has(&body, b"unregistered torrent"),
        "{}",
        String::from_utf8_lossy(&body)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_routes_are_404() {
    let (_dir, _fixture, server) = boot(|cfg| cfg.index_torrent.enabled = false).await;
    let c = client();
    for path in ["/index.torrent", "/index.magnet", "/webseed/index-x/y"] {
        let r = c.get(url(&server, path)).send().await.unwrap();
        assert_eq!(r.status(), 404, "{path}");
        assert_eq!(
            r.text().await.unwrap(),
            "{\"error\":\"index torrent is disabled\"}"
        );
    }
    server.shutdown().await.unwrap();
}
