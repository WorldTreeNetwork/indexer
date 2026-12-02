//! Publisher, pack writers and import.

mod common;

use common::*;
use index_format::{MemStore, SignedManifest};
use index_server::store::{self, Publisher};

#[test]
fn writer_exclusive_and_no_clobber() {
    let d = tempfile::tempdir().unwrap();
    let p = Publisher::open(d.path()).unwrap();
    let w1 = p.pack_writer(5).unwrap();
    assert!(
        p.pack_writer(5).is_err(),
        "second writer for one seq must fail"
    );
    drop(w1);
    // Publish seq 6, then try to publish over it.
    let cfg = index_format::BuildConfig {
        chunk_size: CS,
        max_entries: 1 << 20,
    };
    let mut w = p.pack_writer(6).unwrap();
    let desc = {
        let mut b = index_format::SegmentBuilder::new(cfg, 6, &mut w).unwrap();
        b.push(index_format::Entry::Live(record("a", 1, "x")))
            .unwrap();
        b.finish().unwrap().unwrap()
    };
    w.commit(&desc).unwrap();
    let before = std::fs::read(store::pack_path(d.path(), 6)).unwrap();
    assert!(
        p.pack_writer(6).is_err(),
        "published pack must not be reopened"
    );
    // A writer whose final name appears while it writes must not clobber it.
    let mut w = p.pack_writer(7).unwrap();
    let desc7 = {
        let mut b = index_format::SegmentBuilder::new(cfg, 7, &mut w).unwrap();
        b.push(index_format::Entry::Live(record("b", 2, "y")))
            .unwrap();
        b.finish().unwrap().unwrap()
    };
    std::fs::write(store::pack_path(d.path(), 7), b"someone else").unwrap();
    assert!(w.commit(&desc7).is_err());
    assert_eq!(
        std::fs::read(store::pack_path(d.path(), 7)).unwrap(),
        b"someone else"
    );
    assert_eq!(
        std::fs::read(store::pack_path(d.path(), 6)).unwrap(),
        before
    );
}

#[test]
fn publisher_lock_is_exclusive() {
    let d = tempfile::tempdir().unwrap();
    let p = Publisher::open(d.path()).unwrap();
    assert!(Publisher::try_open(d.path()).unwrap().is_none());
    drop(p);
    assert!(Publisher::try_open(d.path()).unwrap().is_some());
}

/// Successor manifests n+1 (adds seq 3) and n+2 (adds seqs 3, 4), chunks in a MemStore.
fn successors(f: &index_server::testing::Fixture) -> (MemStore, SignedManifest, SignedManifest) {
    let mut mem = MemStore::new();
    let s3 = build_mem(f.cfg, 3, live(vec![record("zz1", 1, "x")]), &mut mem);
    let s4 = build_mem(f.cfg, 4, live(vec![record("zz2", 2, "y")]), &mut mem);
    let mut a = f.manifest.segments.clone();
    a.push(s3.clone());
    let (n1, m1) = f.successor(a).unwrap();
    let mut b = m1.segments.clone();
    b.push(s4);
    let m2 = m1.successor(n1.id(), b, m1.created_unix + 1);
    let n2 = m2.sign(&f.key).unwrap();
    // Copy base chunks too so the source is complete.
    (mem, n1, n2)
}

#[test]
fn concurrent_imports_cannot_go_backwards() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let key = f.public_key();
    let (mem, n1, n2) = successors(&f);
    let holder = Publisher::open(d.path()).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // A reader that must never see a partial manifest.
    let reader = {
        let dir = d.path().to_path_buf();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                store::read_manifest(&dir, &key)
                    .expect("installed manifest always parses and verifies");
            }
        })
    };
    let loser = {
        let dir = d.path().to_path_buf();
        let mem = mem.clone();
        let n1 = n1.clone();
        std::thread::spawn(move || store::import(&dir, &n1, &key, &mem))
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        !loser.is_finished(),
        "importer must wait for the publisher lock"
    );
    let rep = holder.import(&n2, &key, &mem).unwrap();
    assert_eq!(rep.written, vec![3, 4]);
    drop(holder);
    let err = loser
        .join()
        .unwrap()
        .expect_err("stale import must be refused");
    assert!(format!("{err:#}").contains("not newer"), "{err:#}");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    reader.join().unwrap();
    let (s, m) = store::read_manifest(d.path(), &key).unwrap();
    assert_eq!(s.id(), n2.id());
    assert_eq!(m.sequence, 3);
    // No temporary manifest files left behind.
    let tmps: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(tmps.is_empty());
    // Re-importing the installed id is a no-op.
    let rep = store::import(d.path(), &n2, &key, &mem).unwrap();
    assert!(rep.written.is_empty());
}

#[test]
fn failed_import_keeps_prior_manifest() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let key = f.public_key();
    let (mem, n1, _) = successors(&f);
    // A leftover pack of the right length but wrong bytes for seq 3.
    let len = n1.verify(&key).unwrap().segments[2].chunks.len() * CS as usize;
    std::fs::write(store::pack_path(d.path(), 3), vec![0xAB; len]).unwrap();
    let err = store::import(d.path(), &n1, &key, &mem).unwrap_err();
    assert!(format!("{err:#}").contains("does not match"), "{err:#}");
    assert_eq!(
        std::fs::read(store::pack_path(d.path(), 3)).unwrap(),
        vec![0xAB; len]
    );
    assert_eq!(
        store::read_manifest(d.path(), &key).unwrap().0.id(),
        f.signed.id()
    );
}

#[test]
fn unchanged_pack_missing_is_rewritten_truncated_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let key = f.public_key();
    let (mut mem, n1, n2) = successors(&f);
    // Source also holds the base chunks.
    for seg in &f.manifest.segments {
        let bytes = std::fs::read(store::pack_path(d.path(), seg.seq)).unwrap();
        for (i, r) in seg.chunks.iter().enumerate() {
            mem.insert(
                r.root,
                bytes[i * CS as usize..(i + 1) * CS as usize].to_vec(),
            );
        }
    }
    // Missing unchanged pack: rewritten with verification.
    std::fs::remove_file(store::pack_path(d.path(), 1)).unwrap();
    let rep = store::import(d.path(), &n1, &key, &mem).unwrap();
    assert!(rep.written.contains(&1), "{rep:?}");
    assert!(rep.kept.contains(&2), "{rep:?}");
    // Truncated unchanged pack: refused, untouched, manifest unchanged.
    let p2 = store::pack_path(d.path(), 2);
    let full = std::fs::read(&p2).unwrap();
    std::fs::write(&p2, &full[..full.len() - 1]).unwrap();
    let err = store::import(d.path(), &n2, &key, &mem).unwrap_err();
    assert!(
        format!("{err:#}").contains("refusing to replace"),
        "{err:#}"
    );
    assert_eq!(std::fs::read(&p2).unwrap().len(), full.len() - 1);
    assert_eq!(
        store::read_manifest(d.path(), &key).unwrap().0.id(),
        n1.id()
    );
}

/// The lock holds across processes: `index-server import` in a child waits
/// for an in-test publisher, then refuses its stale manifest.
#[test]
fn lock_excludes_other_processes() {
    use index_format::ChunkSink;
    let d = tempfile::tempdir().unwrap();
    let chunks = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let key = f.public_key();
    let (mem, n1, n2) = successors(&f);
    let mut fs = index_format::FsStore::open(chunks.path()).unwrap();
    for id in mem.ids() {
        let b = mem.get(id).unwrap();
        fs.put(&index_format::ChunkRef::of(&b), b.to_vec()).unwrap();
    }
    let mfile = chunks.path().join("n1.ixsm");
    std::fs::write(&mfile, n1.as_bytes()).unwrap();
    let key_hex: String = key.to_bytes().iter().map(|b| format!("{b:02x}")).collect();

    let holder = Publisher::open(d.path()).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_index-server"))
        .args(["import", "--data"])
        .arg(d.path())
        .args(["--publisher-key", &key_hex, "--manifest"])
        .arg(&mfile)
        .arg("--chunks")
        .arg(chunks.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(
        child.try_wait().unwrap().is_none(),
        "child importer must wait for the lock"
    );
    holder.import(&n2, &key, &mem).unwrap();
    drop(holder);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not newer"));
    assert_eq!(
        store::read_manifest(d.path(), &key).unwrap().0.id(),
        n2.id()
    );
}
