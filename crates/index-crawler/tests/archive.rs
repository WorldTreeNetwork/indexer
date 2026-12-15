//! Archive and restore against an in-process door that enforces the real door's hash rule.
use index_crawler::archive::{archive, restore, Door};
use library_format::{snapshot_name, Counters, Field, Head, Reader, Row, SnapshotWriter, VERSION};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    sync::{Arc, Mutex},
};

type Blobs = Arc<Mutex<HashMap<String, Vec<u8>>>>;
fn b58(bytes: &[u8]) -> String {
    bs58::encode(blake3::hash(bytes).as_bytes()).into_string()
}
/// Minimal HTTP/1.1 door: PUT refuses a body whose Blake3 is not the path hash.
fn door() -> (String, Blobs, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let blobs: Blobs = Default::default();
    let log: Arc<Mutex<Vec<String>>> = Default::default();
    let (store, seen) = (blobs.clone(), log.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (method, path) = (
                parts.next().unwrap().to_owned(),
                parts.next().unwrap().to_owned(),
            );
            let mut length = 0usize;
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let hash = path.rsplit('/').next().unwrap().to_owned();
            seen.lock().unwrap().push(format!("{method} {hash}"));
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            let mut store = store.lock().unwrap();
            let (status, out): (&str, Vec<u8>) = match method.as_str() {
                "PUT" if b58(&body) == hash => {
                    store.insert(hash, body);
                    ("200 OK", vec![])
                }
                "PUT" => ("400 Bad Request", vec![]),
                "GET" | "HEAD" => match store.get(&hash) {
                    Some(b) => ("200 OK", b.clone()),
                    None => ("404 Not Found", vec![]),
                },
                _ => ("405 Method Not Allowed", vec![]),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                out.len()
            );
            if method != "HEAD" {
                let _ = stream.write_all(&out);
            }
        }
    });
    (url, blobs, log)
}
fn library(dir: &Path, rows: usize) -> Head {
    std::fs::create_dir_all(dir.join("snapshots")).unwrap();
    let file = snapshot_name(VERSION, "ab").unwrap();
    let mut w =
        SnapshotWriter::compressed(File::create(dir.join("snapshots").join(&file)).unwrap())
            .unwrap();
    for i in 0..rows {
        w.push(&Row {
            identifier: format!("item-{i:05}"),
            btih: [7; 20],
            source_updated: Field::default(),
            creator: Field::source(Some(&serde_json::json!("Adams, Douglas")), true),
            subject: Field::default(),
            date: Field::default(),
            language: Field::default(),
            description: Field::default(),
        })
        .unwrap();
    }
    let (rows, bytes, sha256) = w.finish().unwrap();
    let head = Head {
        version: VERSION,
        lineage: "cd".into(),
        sweep: "ab".into(),
        generation: 3,
        query: "btih:*".into(),
        projection: "short".into(),
        file,
        rows,
        bytes,
        sha256,
        counters: Counters::default(),
    };
    std::fs::write(dir.join("library.json"), serde_json::to_vec(&head).unwrap()).unwrap();
    head
}
#[test]
fn archive_is_idempotent_and_restore_reproduces_the_library() {
    let (url, blobs, log) = door();
    let door = Door::new(&url).unwrap();
    let source = tempfile::tempdir().unwrap();
    let head = library(source.path(), 500);
    let done = archive(source.path(), &door).unwrap();
    assert_eq!(blobs.lock().unwrap().len(), 2);
    let puts = |log: &Arc<Mutex<Vec<String>>>| {
        log.lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("PUT"))
            .count()
    };
    assert_eq!(puts(&log), 2);
    // A second run sends nothing.
    assert_eq!(archive(source.path(), &door).unwrap(), done);
    assert_eq!(puts(&log), 2);
    // Losing the local record re-derives the same hashes and still sends nothing.
    std::fs::remove_file(source.path().join("archive.json")).unwrap();
    assert_eq!(archive(source.path(), &door).unwrap(), done);
    assert_eq!(puts(&log), 2);

    let target = tempfile::tempdir().unwrap();
    let restored = restore(target.path(), &door, &done.bundle_b3).unwrap();
    assert_eq!(restored, head);
    let (mut a, mut b) = (
        Reader::open(source.path()).unwrap(),
        Reader::open(target.path()).unwrap(),
    );
    let mut n = 0;
    while let Some(row) = a.next_row().unwrap() {
        assert_eq!(Some(row), b.next_row().unwrap());
        n += 1;
    }
    assert_eq!(n, 500);
    // Not into a directory that already holds a library.
    assert!(restore(target.path(), &door, &done.bundle_b3)
        .unwrap_err()
        .to_string()
        .contains("clean"));
}
#[test]
fn restore_installs_nothing_from_a_wrong_or_damaged_blob() {
    let (url, blobs, log) = door();
    let door = Door::new(&url).unwrap();
    let source = tempfile::tempdir().unwrap();
    library(source.path(), 200);
    let done = archive(source.path(), &door).unwrap();
    let empty = |d: &Path| {
        !d.join("library.json").exists()
            && std::fs::read_dir(d.join("snapshots")).map_or(true, |mut r| r.next().is_none())
    };

    let t = tempfile::tempdir().unwrap();
    assert!(restore(t.path(), &door, "not-a-hash").is_err());
    assert!(restore(t.path(), &door, &b58(b"absent")).is_err());
    assert!(empty(t.path()));

    // The door returns different bytes under the snapshot's hash.
    let good = blobs
        .lock()
        .unwrap()
        .get(&done.snapshot_b3)
        .unwrap()
        .clone();
    let mut bad = good.clone();
    bad[10] ^= 1;
    blobs.lock().unwrap().insert(done.snapshot_b3.clone(), bad);
    assert!(restore(t.path(), &door, &done.bundle_b3)
        .unwrap_err()
        .to_string()
        .contains("hash"));
    assert!(empty(t.path()));

    // Longer than the head says: stopped at the expected length.
    let mut long = good.clone();
    long.extend_from_slice(&[0; 64]);
    blobs.lock().unwrap().insert(done.snapshot_b3.clone(), long);
    assert!(restore(t.path(), &door, &done.bundle_b3).is_err());
    assert!(empty(t.path()));

    // A bundle that is valid for its own hash but names an unsafe file is refused.
    let mut bundle: serde_json::Value =
        serde_json::from_slice(blobs.lock().unwrap().get(&done.bundle_b3).unwrap()).unwrap();
    bundle["head"]["file"] = serde_json::json!("../ab.jsonl.zst");
    let forged = serde_json::to_vec(&bundle).unwrap();
    let forged_hash = b58(&forged);
    blobs.lock().unwrap().insert(forged_hash.clone(), forged);
    log.lock().unwrap().clear();
    assert!(restore(t.path(), &door, &forged_hash)
        .unwrap_err()
        .to_string()
        .contains("unsafe"));
    assert!(empty(t.path()));

    // Refused on the bundle alone: the snapshot was never requested.
    assert_eq!(*log.lock().unwrap(), vec![format!("GET {forged_hash}")]);

    // A directory with an unfinished sweep is not clean.
    for leftover in ["sweep.json", "pages"] {
        let busy = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(busy.path().join(leftover)).unwrap();
        assert!(restore(busy.path(), &door, &done.bundle_b3)
            .unwrap_err()
            .to_string()
            .contains("clean"));
    }

    blobs.lock().unwrap().insert(done.snapshot_b3.clone(), good);
    assert_eq!(restore(t.path(), &door, &done.bundle_b3).unwrap().rows, 200);
}
