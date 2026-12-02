//! Integration: a real server on an ephemeral port, driven over HTTP.

mod common;

use std::sync::Arc;

use common::*;
use index_format::{
    chunk_root, ChunkRef, Entry, FsStore, Manifest, SegmentBuilder, SignedManifest,
};
use index_server::http::RecordJson;
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::{start, store, Config, ReloadOutcome};
use reqwest::{header, Client, StatusCode};

fn client() -> Client {
    Client::new()
}

#[tokio::test(flavor = "multi_thread")]
async fn manifest_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let s = serve(&f).await;
    let r = client().get(url(&s, "/manifest")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let etag = r.headers()[header::ETAG].to_str().unwrap().to_string();
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(r.headers()["x-manifest-sequence"], "1");
    let body = r.bytes().await.unwrap();
    let signed = SignedManifest::from_bytes(body.to_vec()).unwrap();
    let m = signed.verify(&f.public_key()).unwrap();
    assert_eq!(m, f.manifest);
    let id_hex: String = signed.id().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(etag, format!("\"{id_hex}\""));
    let r = client()
        .get(url(&s, "/manifest"))
        .header(header::IF_NONE_MATCH, &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
    let r = client().head(url(&s, "/manifest")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()[header::CONTENT_LENGTH].to_str().unwrap(),
        body.len().to_string()
    );
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn every_chunk_served_exactly() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    assert!(f.manifest.segments.len() >= 2);
    let s = serve(&f).await;
    let c = client();
    let mut n = 0;
    for r in f.manifest.chunk_refs() {
        let resp = c
            .get(url(&s, &format!("/chunks/{}", r.root.to_hex())))
            .header(header::ORIGIN, "https://peer.example")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let h = resp.headers().clone();
        assert_eq!(
            h[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert_eq!(h[header::ACCEPT_RANGES], "bytes");
        assert_eq!(
            h[header::ETAG].to_str().unwrap(),
            format!("\"{}\"", r.root.to_hex())
        );
        let b = resp.bytes().await.unwrap();
        assert_eq!(b.len(), CS as usize);
        assert_eq!(ChunkRef::of(&b), *r);
        n += 1;
    }
    assert!(n > 4);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranges_conditionals_and_errors() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let s = serve(&f).await;
    let c = client();
    let root = f.manifest.segments[0].chunks[0].root.to_hex();
    let path = url(&s, &format!("/chunks/{root}"));
    let full = c.get(&path).send().await.unwrap().bytes().await.unwrap();

    let r = c
        .get(&path)
        .header(header::RANGE, "bytes=10-99")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        r.headers()[header::CONTENT_RANGE].to_str().unwrap(),
        format!("bytes 10-99/{CS}")
    );
    assert_eq!(r.bytes().await.unwrap(), full.slice(10..100));

    let r = c
        .get(&path)
        .header(header::RANGE, "bytes=-16")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes().await.unwrap(), full.slice(full.len() - 16..));

    let r = c
        .get(&path)
        .header(header::RANGE, format!("bytes={CS}-"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        r.headers()[header::CONTENT_RANGE].to_str().unwrap(),
        format!("bytes */{CS}")
    );

    let r = c
        .get(&path)
        .header(header::RANGE, "bytes=0-1,4-5")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.bytes().await.unwrap().len(), CS as usize);

    let r = c
        .get(&path)
        .header(header::RANGE, "bytes=0-1")
        .header(header::IF_RANGE, "\"other\"")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);

    let r = c
        .get(&path)
        .header(header::IF_NONE_MATCH, format!("\"{root}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_MODIFIED);

    let r = c.head(&path).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()[header::CONTENT_LENGTH].to_str().unwrap(),
        CS.to_string()
    );

    let r = c
        .get(url(&s, &format!("/chunks/{}", "ab".repeat(32))))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = c.get(url(&s, "/chunks/xyz")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // Browser preflight for a ranged GET.
    let r = c
        .request(reqwest::Method::OPTIONS, &path)
        .header(header::ORIGIN, "https://peer.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "range")
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let h = r.headers();
    assert!(h[header::ACCESS_CONTROL_ALLOW_METHODS]
        .to_str()
        .unwrap()
        .contains("GET"));
    assert!(h[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap()
        .to_ascii_lowercase()
        .contains("range"));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn lookups_deltas_and_tombstones() {
    let d = tempfile::tempdir().unwrap();
    let base = vec![
        record("alpha", 1, "Alpha One"),
        record("bravo", 2, "Bravo"),
        record("charlie", 9, "Shared A"),
        record("delta", 9, "Shared B"),
    ];
    let mut f = Fixture::create(d.path(), test_key(3), CS, 1000, live(base)).unwrap();
    let s = serve(&f).await;
    let c = client();

    let r = c.get(url(&s, "/v1/items/alpha")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-manifest-sequence"], "1");
    let j: RecordJson = r.json().await.unwrap();
    assert_eq!(j, RecordJson::from(record("alpha", 1, "Alpha One")));
    assert_eq!(j.infohash, "01".repeat(20));

    let r = c
        .get(url(&s, &format!("/v1/infohash/{}", "09".repeat(20))))
        .send()
        .await
        .unwrap();
    let v: Vec<RecordJson> = r.json().await.unwrap();
    assert_eq!(
        v.iter().map(|r| r.identifier.as_str()).collect::<Vec<_>>(),
        ["charlie", "delta"]
    );

    assert_eq!(
        c.get(url(&s, "/v1/items/nope"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        c.get(url(&s, &format!("/v1/infohash/{}", "07".repeat(20))))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        c.get(url(&s, "/v1/infohash/zz"))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    // Delta: A updated, B deleted.
    f.append_delta(vec![
        Entry::Live(record("alpha", 1, "Alpha Two")),
        Entry::Tombstone("bravo".into()),
    ])
    .unwrap();
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    let j: RecordJson = c
        .get(url(&s, "/v1/items/alpha"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(j.title, "Alpha Two");
    assert_eq!(
        c.get(url(&s, "/v1/items/bravo"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let h: serde_json::Value = c
        .get(url(&s, "/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(h["status"], "ok");
    assert_eq!(h["sequence"], 2);
    assert_eq!(h["segments"], 2);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn import_from_fsstore_then_serve() {
    let src_dir = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let key = test_key(11);
    let mut fs = FsStore::open(src_dir.path()).unwrap();
    let cfg = index_format::BuildConfig {
        chunk_size: CS,
        max_entries: 1 << 20,
    };
    let desc = {
        let mut b = SegmentBuilder::new(cfg, 1, &mut fs).unwrap();
        for r in synthetic_records(600) {
            b.push(Entry::Live(r)).unwrap();
        }
        b.finish().unwrap().unwrap()
    };
    let mut m = Manifest::genesis(key.verifying_key().to_bytes(), CS, 1);
    m.sequence = 1;
    m.segments = vec![desc];
    let signed = m.sign(&key).unwrap();
    let rep = store::import(data.path(), &signed, &key.verifying_key(), &fs).unwrap();
    assert_eq!(rep.written, vec![1]);

    let s = start(Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(data.path(), key.verifying_key())
    })
    .await
    .unwrap();
    for r in m.chunk_refs() {
        let b = client()
            .get(url(&s, &format!("/chunks/{}", r.root.to_hex())))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(chunk_root(&b), r.root);
    }
    let j: RecordJson = client()
        .get(url(&s, "/v1/items/item-000123"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(j.identifier, "item-000123");
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupt_chunk_is_500_for_fetch_and_lookup() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    // Corrupt chunk 0 of segment 1 (record blocks) on disk before the server maps it.
    let p = store::pack_path(d.path(), 1);
    let mut bytes = std::fs::read(&p).unwrap();
    bytes[100] ^= 0xff;
    std::fs::write(&p, bytes).unwrap();
    let s = serve(&f).await;
    let root = f.manifest.segments[0].chunks[0].root.to_hex();
    let r = client()
        .get(url(&s, &format!("/chunks/{root}")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 500);
    let body = r.text().await.unwrap();
    assert!(body.contains("error"), "{body}");
    assert!(body.len() < 200);
    let r = client()
        .get(url(&s, "/v1/items/item-000000"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 500);
    // An untouched chunk still serves.
    let other = f.manifest.segments[1].chunks[0].root.to_hex();
    assert_eq!(
        client()
            .get(url(&s, &format!("/chunks/{other}")))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupt_chunk_with_matching_etag_is_304() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let p = store::pack_path(d.path(), 1);
    let mut bytes = std::fs::read(&p).unwrap();
    bytes[100] ^= 0xff;
    std::fs::write(&p, bytes).unwrap();
    let s = serve(&f).await;
    let root = f.manifest.segments[0].chunks[0].root.to_hex();
    let r = client()
        .get(url(&s, &format!("/chunks/{root}")))
        .header(header::IF_NONE_MATCH, format!("\"{root}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(r.headers()[header::ETAG], format!("\"{root}\""));
    assert_eq!(r.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(r.bytes().await.unwrap().is_empty());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_refusals() {
    // Missing pack.
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    std::fs::remove_file(store::pack_path(d.path(), 2)).unwrap();
    let e = start(Config::new(d.path(), f.public_key()))
        .await
        .err()
        .expect("must refuse");
    assert!(format!("{e:#}").contains("segment 2"), "{e:#}");
    // Wrong key.
    let d2 = tempfile::tempdir().unwrap();
    let _f2 = base_fixture(d2.path());
    let e = start(Config::new(d2.path(), test_key(8).verifying_key()))
        .await
        .err()
        .expect("must refuse");
    let msg = format!("{e:#}");
    assert!(
        msg.contains("signature") || msg.contains("publisher"),
        "{msg}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_requests_share_snapshot() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let s = serve(&f).await;
    let roots: Arc<Vec<String>> =
        Arc::new(f.manifest.chunk_refs().map(|r| r.root.to_hex()).collect());
    let mut js = tokio::task::JoinSet::new();
    for t in 0..16 {
        let c = client();
        let base = url(&s, "");
        let roots = roots.clone();
        js.spawn(async move {
            for i in 0..20 {
                let root = &roots[(t * 7 + i) % roots.len()];
                let r = c.get(format!("{base}/chunks/{root}")).send().await.unwrap();
                assert_eq!(r.status(), 200);
                let b = r.bytes().await.unwrap();
                assert_eq!(chunk_root(&b).to_hex(), *root);
                let id = format!("item-{:06}", (t * 31 + i * 17) % 1500);
                let r = c.get(format!("{base}/v1/items/{id}")).send().await.unwrap();
                assert_eq!(r.status(), 200);
            }
        });
    }
    while let Some(r) = js.join_next().await {
        r.unwrap();
    }
    s.shutdown().await.unwrap();
}
